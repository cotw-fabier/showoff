# For agents working in this repo

Read, in this order: `docs/spec/SPEC.md`, `docs/CONVENTIONS.md`,
`docs/notes/README.md`, then the plan of the wave you are part of
(`docs/notes/WAVE_<id>.md`) and the notes files of packages yours depends on.

Rules that are easy to get wrong:

1. Use `tool/flutter` and `tool/dart`. The `flutter` on PATH is a different
   SDK and cannot build this app.
2. Stay inside your package's owned paths. Anything else is a Request in your
   notes file.
3. `make check` must pass before you report done, and your notes carry the
   real output.
4. Do not commit, branch or push.
5. Do not run a bare `cargo clean`, change system settings, reset macOS
   privacy permissions or install global tools.
6. No GPL or AGPL code, linked or copied (spec section 9).
7. No personal details in requests to outside services.
