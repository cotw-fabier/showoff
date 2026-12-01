# docs/notes: waves, packages and the cross-package mailbox

The convention is labyrinth's, adapted for ShowOff.

## M-waves and timestamp waves

- An **M-wave** is a large objective from `docs/spec/SPEC.md` section 7
  (M0 to M8). Each has `docs/notes/M<n>.md`: its exit criteria, the timestamp
  waves that carried it out, and its outcome.
- A **timestamp wave** is one planned batch of work inside an M-wave. It is
  named by the time its plan was created, to the second, in local time:
  `20261130141126`.
  - The plan is `docs/notes/WAVE_<id>.md`, titled `# Wave <id>: <topic>`.
  - Packages are `<id>-0`, `<id>-1` and so on. `-0` is the spec package. Inside
    one plan, `-2` alone is enough.
  - A package's notes file is `docs/notes/<id>-<n>.md`.
  - The branch is `w/<id>`.
  - The id never changes, even when the plan is rewritten.

## Exclusive paths

Every package owns its paths exclusively; the plan lists them. That is what
lets several packages run at once. When a package needs something outside its
paths (a workspace dependency, a spec change, a shared file), it does not
reach across. It writes the need in its notes file and the integrator applies
it.

## The notes file

One per package, owned by that package alone. Two kinds of entry:

- **Requests.** A change needed outside the package's paths: exactly what,
  where and why, so it can be applied without a question.
- **Decisions.** Anything done that the spec does not describe or that
  contradicts it: a version that had to move, an API that turned out
  different, a workaround, a limit that was hit. The next package reads this
  before it starts.

A spike package adds a third: **Findings**, with the measured numbers, the
command that produced them, the real output, and a go / no-go.

Keep it short. Say the real reason. If the spec is now wrong, name the section.

## Definition of done for a package

- `make check` passes for everything the package touched (formatters,
  `cargo clippy -D warnings`, `dart analyze`, tests).
- The notes file carries real output, not a description of it.
- Nothing outside the owned paths changed.
- Spike code under `spikes/` is exempt from the lint rules but must build and
  run from a clean checkout with the command its notes give.
