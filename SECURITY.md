# Security

Seshat runs commands on your machine, keeps API keys and talks to model providers, so a flaw in it matters. Thank you for
reporting one with care.

## Reporting

Please do **not** open a public issue. Use GitHub's private vulnerability reporting for this repository (the *Security*
tab, *Report a vulnerability*). Say what you found, how to reproduce it, which version, and what it lets someone do. You
will get an answer to say it arrived; a fix or a reasoned "not a vulnerability" follows as soon as it can.

## What counts

The parts that confine or protect: the sandbox sidecar (`sidecars/seshat-sandboxd`: Landlock and seccomp on Linux, the
`project` and `strict` profiles on Windows), the egress policy (`seshat-core-egress`), the permission and approval flow, the key
storage (the system keyring, or `secrets.json` readable only by its owner), the local HTTP face and its token
(`seshat-serve`), and the handling of files and paths by the tools. A way out of the sandbox, to read what a denied folder
holds, to reach the network when it is off, or to run a command without the person's approval, is a vulnerability.

The sandbox's known limits are written in [ADR 0015](docs/decisions/0015-linux-sandbox-landlock-and-seccomp.md) and
[docs/install-linux.md](docs/install-linux.md); a report about one of them is welcome, but it is not new.

## Supported versions

Seshat is young: only the latest release, and the `main` branch, are fixed.
