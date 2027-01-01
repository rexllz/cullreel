# Contributing to cullreel

For a bug report, include the operating system, the browser and the file
format. Reproduce it with the [demo set](README.md#try-it-without-your-own-photos)
if you can, and do not attach personal photos. Use [private reporting](SECURITY.md)
for security issues.

## Check a change

```sh
cd rust
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

Run the app on the demo set as well. Move a shot to the Trash and undo it, and
trim the demo clip. For a page change, try a narrow window too. The media code
differs between Linux and macOS, so say which system you used.

On Linux, `./package-linux.sh` builds the download into `dist/`.

[How it works](docs/guide.md#how-it-works) lists the source files by task.
