# Security

## Report a problem

Use [GitHub's private report form](https://github.com/rexllz/cullreel/security/advisories/new)
for issues in the current `main` branch. Include the operating system, the
browser and steps with the [demo set](README.md#try-it-without-your-own-photos).
Omit personal photos, logs, QR codes and session links.

## How your files are protected

- **Nothing leaves your network.** There are no calls to the internet,
  analytics or third-party services, and the page loads no external scripts or
  fonts.
- **Local only by default.** The server listens on `127.0.0.1`, so other
  devices on your network cannot reach it.
- **Phone access is opt-in.** Only while you switch it on does the app also
  answer on every local network address (printing the phone URL in the terminal
  and showing a QR code on this computer). When the computer has a Wi-Fi
  address, that is the address in the QR code. If a firewall is enabled, it must
  allow that TCP port (8777 by default), or the phone never reaches the page.
  Local browser use does not need that. The phone gets its own random key, which
  stops working the moment you switch phone access off or quit cullreel. From
  the phone you can review, download and trash within the open folder only:
  choosing folders, trimming videos, sending to phone, toggling phone access,
  and quitting the server stay on this computer.
- **Phone access is not encrypted.** The connection is plain HTTP inside your
  network, so files you view or download travel in the clear. Use phone access
  on a network you trust and switch it off afterwards.
- **Session key & browser hardening.** Every request requires the random
  session key, state-changing requests need both the `HttpOnly; SameSite=Lax`
  cookie and the page's `X-Token` header, unknown `Host` headers are rejected,
  and responses forbid framing and external resources.
- **Trash, not delete.** Deleted files and original videos replaced by a trim
  always go to the Trash and can be restored with Undo or from the file manager
  until you empty the Trash. On Linux, a camera card or external drive uses
  that volume's own Trash.
- **Read-only until you act.** Scanning, thumbnails, filmstrips, scores and the
  index live in the [platform cache](docs/guide.md#where-data-is-stored). Your media folder is only
  modified when you explicitly move files to Trash or apply a video trim.
