# Notes for agents and contributors

Musical time: tempo, meter, transport and an integer tempo map. One crate, `orrery-time`, with no dependencies.

Read [README.md](README.md) first: it says what exists today and what is planned. Do not use or document a planned API.

## Rules

- **No unsafe code.** Every crate forbids it.
- **No dependencies.**
- **Exact.** Ticks and frames convert there and back without loss, with the same frames on every target.
- **Defended input.** A zero or non-finite rate or tempo gives a sane default, never NaN.
- **A change comes with the test that fails without it.**

## Before you push

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked --no-fail-fast -- --test-threads 2
```

These are the commands of [the CI workflow](.github/workflows/ci.yml). `rust-toolchain.toml` pins the Rust version, and `rustup` installs it on first use.
