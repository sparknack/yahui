# Working on Yahui

For people and coding agents working in this repository. The design and the protocol are in [docs/README.md](docs/README.md) and [protocol/README.md](protocol/README.md); this file says how to work. When a task's own instructions conflict with this file, the task wins; for everything the task does not say, follow this file. Build and test commands: [CONTRIBUTING.md](CONTRIBUTING.md).

## 1. Three layers, each answering to the protocol

```mermaid
flowchart LR
    A["agent adapters<br/>core/yahui-agents"] -- protocol messages --> P["message protocol<br/>core/yahui-protocol · docs/03-agents"]
    P -- protocol messages --> G["GUI<br/>chat page · Mac · iPhone · iPad"]
    G -- protocol actions --> P
    P -- protocol actions --> A
```

| Layer | Responsible for | Does not |
| --- | --- | --- |
| Agent adapters | Turn session records and the terminal screen into protocol messages; translate protocol actions into that agent's own keys; state how far each capability is supported | care how anything is drawn |
| Message protocol | Define messages, states, capabilities, actions and reason codes | contain details of one GUI or one agent's implementation |
| GUI | Draw only what is in the protocol and send only protocol actions | branch on the agent's name, read session records, or know about keys |

- When the GUI needs to behave differently, it decides by **capabilities and fields** ("has the steer capability", "this message is queued"), never by which agent it is.
- The protocol keeps changing as real agents are integrated, and it may carry fields specific to one agent. The order is fixed: **change the protocol first, then let each side follow**. No special cases in the GUI to suit one agent.

## 2. One feature, one change

A feature or a fix is one piece of work across every layer it touches: the protocol change (fields, states, actions, reason codes, and the protocol documents), the adapter side and the GUI side are written together and land together. Inside it the protocol is written first, and the two sides still meet only through the protocol.

## 3. How each layer is verified

| Layer | Verified by | Real agents |
| --- | --- | --- |
| Agent adapters | Test data: "observed records and screen → the protocol messages they must produce"; for actions: "protocol action → the keys pressed" | **Only in this layer.** Observe once, write the shape down as test data (in your own words), then reuse it |
| Message protocol | Type and serialization tests; hub and source end to end with a fake agent | Not needed |
| GUI | Constructed protocol data covering every message, state and capability; page tests run in both Chromium and WebKit | **Not needed.** Changing the GUI never needs a real agent |
| Native interface | Unit tests for the pure logic; real clicks and real typing before a release | Not needed |

Two rules that keep things from falling through the gaps:

- **Every protocol field says how the GUI uses it, one of three:** *display* (drawn for the user), *control* (not drawn, but decides behaviour, such as sorting, matching, or whether a button is offered), or *unused* (auxiliary, or only for other components). Not every field must be displayed; no field may be unclaimed. A field the adapter reads and the protocol carries, but that nobody draws although it should be drawn, is the gap layering makes most likely. A new field gets its class in the protocol documents; fields classed display or control get GUI tests.
  - The classes live in `protocol/agent-field-claims.json` (the only source). `node scripts/check-agent-field-claims.mjs` checks that every field of the Rust types that reaches the page has a class, and that the page code uses every display or control field; the page test `apple/Packages/YahuiApp/Tests/chat/fieldclaims.test.mjs` runs it.
- **One capability table per agent:** for every capability in the protocol, "complete / partial / unsupported", and "observed / inferred". Inferred cells must be marked, with what happens if the guess is wrong.
  - There is exactly one table: [docs/03-agents/03.04-agent-capabilities.md](docs/03-agents/03.04-agent-capabilities.md). Any change to an adapter that changes a cell updates the table in the same change.

End to end tests are smoke tests only: per release, one or two agents through the most basic send and receive, to confirm the layers connect. No feature-by-feature end to end tests.

Timing problems (for example "how long after delivery the record appears") cannot be caught by static data; smoke tests and daily use find them. Once found, they become adapter test data.

## 4. How much to verify

- By default, verify only what changed.
- Every fix comes with a test that **fails before the fix**.
- Checks that already passed are not rerun because of unrelated changes; rerun only what the new code touches.
- Only real clicks and real typing count as interface verification; driving internal interfaces does not.
- Say clearly in a report or PR **what was not proven**.
- Keep mechanisms simple: when something breaks, look for the general, basic way of doing it and delete the special cases it replaces, instead of stacking special fixes on a complex design.

## 5. Documentation

- `docs/` describes the design and its end state, not progress. Gaps between design and implementation go only into a `## Current Status` section at the end of the affected document. Content rules: [docs/README.md](docs/README.md).
- Decisions that change topology, the protocol split, data ownership or trust boundaries go into [docs/00-design-decisions.md](docs/00-design-decisions.md) first.
- Wire fields and examples are in `protocol/`; when `docs/` and `protocol/` disagree, `protocol/` wins.

## 6. Boundaries

- Third-party code is not copied into the repository. Bundled libraries record their license (see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)); patches to upstream projects stay patch files.
- Observe real agents only with test sessions in a test directory. **Never read anyone's real session files**, and no session content goes into the repository, fixtures or reports. Fixture text is written by hand or comes from synthetic test sessions.
- No real host names, user names, domains, addresses or credentials in the repository. Examples use `relay.example.com`, `/Users/example`, `machine-a`.
- Never change a user's agent configuration, and never log in to or out of any account on their behalf.
- Every CLI process launched directly by Yahui must honor the system proxy settings of the machine where it runs. Never bypass those settings or fall back to a direct connection when the configured proxy fails. CLI processes running inside Herdr panes are outside this rule.
