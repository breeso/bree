# Security

Bree runs rules in a sandbox: no files, network, clock or randomness, with step, memory and time limits ([The runtime](docs/runtime.md)). A way for a rule to escape the sandbox, exceed its limits, or crash the host process is a security issue, and so is anything in `bree serve` or the C ABI that a caller could abuse.

## Reporting a vulnerability

Report it privately through [GitHub's private vulnerability reporting](https://github.com/breeso/bree/security/advisories/new) (the **Report a vulnerability** button on the Security tab). Include the rule, the input, and what happened. Please do not open a public issue.

You will get a reply within a week. Once a fix is released, the advisory is published with credit to you, unless you prefer otherwise.

## Supported versions

Bree is at 0.1. Fixes go into the latest commit on `main` and the next release.
