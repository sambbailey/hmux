//! The character a teammate is drawn as, picked at random when it starts.

/// The names in `ui/src/app/mate/looks.ts`, which has the drawings. Saved with the
/// teammate, so one is never renamed; a name the UI does not know falls back there.
#[rustfmt::skip]
pub const LOOKS: &[&str] = &[
    // Animals
    "cat",
    "fox",
    "bear",
    "panda",
    "rabbit",
    "mouse",
    "dog",
    "frog",
    "owl",
    "penguin",
    "chick",
    "duck",
    "snake",
    "turtle",
    "fish",
    "octopus",
    "crab",
    "whale",
    "bat",
    "bee",
    "butterfly",
    "snail",
    "ladybird",
    "spider",
    "elephant",
    "monkey",
    "pig",
    "cow",
    "lion",
    // Monsters
    "ghost",
    "slime",
    "skull",
    "cyclops",
    "demon",
    "invader",
    "squid",
    "vampire",
    "mummy",
    "bolts",
    "zombie",
    "three-eyes",
    "fuzzy",
    "worm",
    "golem",
    "imp",
    "jellyfish",
    "yeti",
    // Mythical
    "dragon",
    "unicorn",
    "phoenix",
    "cerberus",
    "medusa",
    "mermaid",
    "nessie",
    "genie",
    "fairy",
    "hydra",
    "sphinx",
    // Robots and space
    "robot",
    "box-bot",
    "droid",
    "visor",
    "telly",
    "dome-bot",
    "astronaut",
    "alien",
    "ufo",
    "rocket",
    "planet",
    "star",
    "moon",
    "sun",
    "drone",
    // People
    "artist",
    "viking",
    "aviator",
    "wizard",
    "hood",
    "builder",
    "royal",
    "antenna",
    "chef",
    "top-hat",
    "pirate",
    "ninja",
    "knight",
    // Sushi
    "nigiri",
    "maki",
    "prawn",
    "temaki",
    "onigiri",
    "roe",
    "tamago",
    "soy-sauce",
    // Food, plants and things
    "mushroom",
    "cactus",
    "flower",
    "pumpkin",
    "apple",
    "carrot",
    "ice-cream",
    "burger",
    "coffee",
    "egg",
    "flame",
    "cloud",
    "drop",
    "bomb",
    "dice",
];

/// A random character that is not in `taken`, or any once all are.
pub fn pick(taken: &[String]) -> String {
    let free: Vec<&str> = LOOKS
        .iter()
        .copied()
        .filter(|l| !taken.iter().any(|t| t == l))
        .collect();
    let from = if free.is_empty() { LOOKS } else { &free };
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).expect("OS random source unavailable");
    from[u32::from_le_bytes(buf) as usize % from.len()].to_string()
}

#[cfg(test)]
mod tests {
    use super::{pick, LOOKS};

    #[test]
    fn pick_leaves_out_the_taken_until_none_are_left() {
        let mut taken = Vec::new();
        for _ in LOOKS {
            let look = pick(&taken);
            assert!(!taken.contains(&look), "{look} twice");
            taken.push(look);
        }
        assert!(LOOKS.contains(&pick(&taken).as_str()));
    }

    #[test]
    fn the_ui_draws_exactly_these() {
        let ts = include_str!("../../../ui/src/app/mate/looks.ts");
        let drawn: Vec<&str> = ts
            .split_once("const DRAWN = {")
            .and_then(|(_, rest)| rest.split_once("\n};"))
            .unwrap()
            .0
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter_map(|l| l.split_once(": "))
            .map(|(name, _)| name.trim().trim_matches('\''))
            .collect();
        assert_eq!(drawn, LOOKS);
    }
}
