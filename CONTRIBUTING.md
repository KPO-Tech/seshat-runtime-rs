# Contributing

Seshat is built one step of the [roadmap](docs/roadmap/README.md) at a time. Read [AGENTS.md](AGENTS.md) first: it is the
rulebook of this repository (the roadmap, the Rust rules, the tests, the checks), and it applies to every contributor.

- **Start from an issue or a roadmap step.** A change that is not a step there, or an idea, starts as a discussion.
- **Run `cargo xtask check`** (and `npm run typecheck` and `npm test` in `apps/seshat-studio` for the page) before a pull
  request, and say what you ran. A check that could not run is a limitation, not a pass.
- **Conventional Commits**, in English; one concern per commit; stage the files you changed, not everything.
- **Tests offline.** No network, no real credentials; a test of a real provider is opt-in (`SESHAT_LIVE_TESTS=1`).

## Licence and sign-off

Everything here is under the [Apache License 2.0](LICENSE). By sending a change you agree that it is licensed the same way.
Sign each commit off to say you have the right to send it (the
[Developer Certificate of Origin](https://developercertificate.org/)): `git commit -s` adds the line
`Signed-off-by: Your Name <you@example.com>`, with your real name. A pull request with unsigned commits is asked to sign
them before it is read.

Code copied from another project goes with its notice and a row in [docs/provenance.md](docs/provenance.md); see AGENTS.md.

## Security problems

Do not open a public issue for a security problem: see [SECURITY.md](SECURITY.md).
