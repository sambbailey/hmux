//! What an agent's simulator tools do to a device: a call's arguments as a
//! gesture or typing, and that as the steps the driver is given.
//!
//! What an agent types goes into those steps and nowhere else: no error here
//! repeats it.

use std::time::Duration;

use serde_json::{json, Value};

use crate::sim_control::SimStep;

const TAP: Duration = Duration::from_millis(60);
const SWIPE_MOVES: u32 = 16;
const SWIPE_STEP: Duration = Duration::from_millis(20);
/// The finger rests before it lifts, so that the screen doesn't fling.
const SWIPE_REST: Duration = Duration::from_millis(100);
const MAX_TEXT: usize = 2000;
const MAX_STEPS: usize = 8;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

/// Points are pixels of the picture the agent was given.
pub(crate) enum Input {
    Tap(Point),
    Swipe(Point, Point),
    Type(String),
    /// A key's HID usage; None is the Home button.
    Press(Option<u32>),
}

/// Where a finger went, 0 to 1 of the picture as shown.
pub(crate) struct Gesture {
    pub from: Point,
    pub to: Option<Point>,
}

impl Input {
    /// None for a look.
    pub fn parse(tool: &str, args: &Value) -> Result<Option<Input>, String> {
        let point = |x: &str, y: &str| {
            let number = |key: &str| {
                args[key].as_f64().ok_or_else(|| {
                    format!("{key} must be a number, in pixels of the last picture.")
                })
            };
            Ok::<_, String>(Point {
                x: number(x)?,
                y: number(y)?,
            })
        };
        Ok(Some(match tool {
            "sim_tap" => Input::Tap(point("x", "y")?),
            "sim_swipe" => Input::Swipe(point("from_x", "from_y")?, point("to_x", "to_y")?),
            "sim_type" => match args["text"].as_str() {
                Some(s) if !s.is_empty() && s.chars().count() <= MAX_TEXT => Input::Type(s.into()),
                _ => return Err(format!("text must be 1 to {MAX_TEXT} characters.")),
            },
            "sim_press" => Input::Press(match args["key"].as_str() {
                Some("home") => None,
                Some("return") => Some(40),
                Some("delete") => Some(42),
                _ => return Err("key must be \"home\", \"return\" or \"delete\".".into()),
            }),
            _ => return Ok(None),
        }))
    }

    /// The `steps` of one call; all of them are good, or none is done.
    pub fn parse_steps(args: &Value) -> Result<Vec<Input>, String> {
        let steps = args["steps"].as_array().map_or(&[][..], Vec::as_slice);
        if steps.is_empty() || steps.len() > MAX_STEPS {
            return Err(format!("steps must be a list of 1 to {MAX_STEPS}."));
        }
        let one = |(i, step): (usize, &Value)| {
            let tool = match step["do"].as_str() {
                Some("tap") => "sim_tap",
                Some("swipe") => "sim_swipe",
                Some("type") => "sim_type",
                Some("press") => "sim_press",
                _ => "",
            };
            Input::parse(tool, step)
                .and_then(|input| {
                    input.ok_or_else(|| "do must be tap, swipe, type or press.".into())
                })
                .map_err(|why| format!("Step {}: {why}", i + 1))
        };
        steps.iter().enumerate().map(one).collect()
    }

    /// A finger on the screen: it needs a picture to point into.
    pub fn touches(&self) -> bool {
        matches!(self, Input::Tap(_) | Input::Swipe(..))
    }

    /// The steps, and the gesture if it is one. `picture` is the (width,
    /// height, orientation) the points are pixels of.
    pub fn steps(
        &self,
        picture: Option<(u32, u32, u32)>,
    ) -> Result<(Vec<SimStep>, Option<Gesture>), String> {
        let shown = |p: Point| {
            let (w, h, _) = picture.ok_or("there is no picture")?;
            let (width, height) = (f64::from(w), f64::from(h));
            if !(0.0..width).contains(&p.x) || !(0.0..height).contains(&p.y) {
                let (x, y) = (p.x, p.y);
                return Err(format!(
                    "({x}, {y}) is outside the picture, which is {w} by {h}."
                ));
            }
            Ok(Point {
                x: p.x / width,
                y: p.y / height,
            })
        };
        let orientation = picture.map_or(0, |p| p.2);
        let finger = |phase: &str, p: Point| {
            SimStep::Send(json!({"t": "touch", "phase": phase, "x": p.x, "y": p.y}))
        };
        let send = |event: Value| SimStep::Send(event);
        Ok(match *self {
            Input::Tap(at) => {
                let from = shown(at)?;
                let p = upright(from, orientation);
                let steps = vec![finger("down", p), SimStep::Wait(TAP), finger("up", p)];
                (steps, Some(Gesture { from, to: None }))
            }
            Input::Swipe(a, b) => {
                let (from, to) = (shown(a)?, shown(b)?);
                let (a, b) = (upright(from, orientation), upright(to, orientation));
                let mut steps = vec![finger("down", a)];
                for i in 1..=SWIPE_MOVES {
                    let t = f64::from(i) / f64::from(SWIPE_MOVES);
                    let p = Point {
                        x: a.x * (1.0 - t) + b.x * t,
                        y: a.y * (1.0 - t) + b.y * t,
                    };
                    steps.extend([SimStep::Wait(SWIPE_STEP), finger("move", p)]);
                }
                steps.extend([SimStep::Wait(SWIPE_REST), finger("up", b)]);
                (steps, Some(Gesture { from, to: Some(to) }))
            }
            Input::Type(ref s) => (vec![send(json!({"t": "text", "s": s}))], None),
            Input::Press(None) => (vec![send(json!({"t": "home"}))], None),
            Input::Press(Some(usage)) => {
                let key = |down| send(json!({"t": "key", "usage": usage, "down": down}));
                (vec![key(true), key(false)], None)
            }
        })
    }
}

/// As `unturned` in `ui/src/app/sim/sim-touch.ts`: where a point of the shown
/// picture, turned clockwise by `orientation`, is on the upright device.
fn upright(p: Point, orientation: u32) -> Point {
    let (x, y) = match orientation {
        90 => (p.y, 1.0 - p.x),
        180 => (1.0 - p.x, 1.0 - p.y),
        270 => (1.0 - p.y, p.x),
        _ => (p.x, p.y),
    };
    Point { x, y }
}
