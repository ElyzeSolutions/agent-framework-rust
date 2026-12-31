# Test cases for blocks

The JSON files have no Rust in them, so another program that cuts or shows blocks can use them too. All cases register
one fence name: `card`.

## `cutter.json`

A list of cases. Each case has a `name`, `steps` and `blocks`.

| Step | Meaning |
| --- | --- |
| `["push", text, out]` | New text arrives. |
| `["flush", out]` | The open text waited long enough. |
| `["finish", end, out]` | The text ends. `end` is `complete`, `interrupted` or `cut`. |

- `out` is all text that this step gives.
- `blocks` has the kind and the text of each block at the end, and more facts where they matter: `language`, `name`,
  `end` (`complete` when it is missing) and `defines`.
- `early` is `[step, name]`: after this step (from 0), a registered fence with this name is open and has no text yet.

Each case must give the same blocks when the text arrives one character at a time. The text of the single steps can
differ then, but not all text together.

## `pace.json`

- `in` has `[time, "push", text]` and `[time, "finish", end]`. Times are in milliseconds.
- `shows` has `[time, text]`: all text that goes out at this time.
- The gap is 100, the pause 800, the longest wait 1,500 and the first wait 700.
- The clock of the test stops at each deadline that the pace gives.

## `t3code.json`

Input texts from the tests of [T3 Code](https://github.com/pingdotgg/t3code), MIT License. See `NOTICE` and
`licenses/t3code.txt`. The properties in `always.rs` use them. The expected cuts of T3 Code are not here, because this
crate cuts tables, code and blank lines in another way.
