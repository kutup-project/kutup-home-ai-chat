# Security

## Reporting a vulnerability

Please report security problems privately through GitHub's private vulnerability reporting:
open the repository's **Security** tab and choose **Report a vulnerability**
(<https://github.com/kutup-project/kutup-home-ai-chat/security/advisories/new>).

Do not open a public issue for a vulnerability, and please do not send reports by e-mail.

Helpful in a report: the version or commit, the relevant part of the configuration (without
secrets), and the steps to reproduce.

## Supported versions

Only the latest commit on the default branch is supported; fixes are not backported.

## Scope notes

- The app is meant to run behind a reverse proxy that terminates TLS.
- Models and web pages are untrusted input: `web_fetch` only connects to public addresses, and
  Markdown, math and diagrams from model output are sanitized before they are shown. Reports of
  ways around either are welcome.
