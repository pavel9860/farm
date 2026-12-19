# Security policy

## Supported versions

Only the latest release (currently the 1.0 release candidate) and `main`
receive fixes.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability
reporting: **Security** tab → **Report a vulnerability**. Include the farm
version (`farm --version`), your platform, and the steps to reproduce.

You can expect an acknowledgement within a week. Fixes are released with a
note in `CHANGELOG.md`.

## Scope

Of particular interest, because farm handles untrusted input and deletes
files:

- archive extraction escaping its destination (paths, symlinks, bombs);
- SFTP: host-key handling, authentication, no-clobber rename;
- deletes that follow symlinks or cross mounts;
- running programs named by a repository or configuration (git filters,
  associations, the user menu).

farm's `[safety]` settings guard its own operations only; they are not a
sandbox against other programs.
