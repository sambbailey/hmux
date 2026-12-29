# Random teammate characters: design

*2026-12-29 · status: approved by the owner in chat 2026-12-29*

Mock: `docs/design/teammate-icons-100-mock.html`. Changes "Characters" in the teammate characters design of the same day.

**Intent.** Teams should look varied: every new teammate gets a random character instead of the one its job had.

**Design**

- 109 characters, 10×10 and one colour: animals, monsters, mythical, robots and space, people, sushi, food and things.
- The colour is still the job. Only the drawing is random.
- Picked when the teammate starts, saved with it, and never twice in one team while any are free. Teammates that left still count: they may be back.
- Without a saved one (terminal tabs' teams, teammates from before, an older remote) the name decides, so it is stable but may repeat.
- Tab menu, Character: the jobs as before, then New Character, which picks another at random.

**Approaches.** Picked: a random drawing with the job's colour, stored by name. Not picked: drawing and colour both random (the job is lost); a drawing worked out from the name only (nothing to store, but not random, repeats within a team, and changes with a rename).

**Limits.** A line in the lead's chat about a teammate that has since been removed shows the character its name gives, not the one it had.
