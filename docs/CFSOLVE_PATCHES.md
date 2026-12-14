# cfsolve patches (third-party, MIT)

`cfsolve` is not vendored in this repo; it is built from the `turnstile-kit` zip on
the build host. These are the edits applied there so a rebuild is reproducible.

## 1. Restore files the zip's `include` list dropped

`cargo build` fails before compiling anything:

```
error: couldn't read `vendor/btls-sys/build/main.rs`
error[E0583]: file not found for module `identity` (vendor/wreq/src/tls/trust/identity.rs)
```

Both crates ship a `Cargo.toml` `include` list that omits the missing paths, so the
zip is incomplete. Restore them from crates.io **without overwriting the patches**:

```bash
cd turnstile-kit/rust/cfsolve
curl -sSL -o /tmp/btls.crate https://static.crates.io/crates/btls-sys/btls-sys-0.5.6.crate
tar -xzf /tmp/btls.crate -C /tmp/btlsx
cp -r /tmp/btlsx/btls-sys-0.5.6/build vendor/btls-sys/build

curl -sSL -o /tmp/wreq.crate https://static.crates.io/crates/wreq/wreq-0.16.1.crate
tar -xzf /tmp/wreq.crate -C /tmp/x_wreq
cp -rn /tmp/x_wreq/wreq-0.16.1/. vendor/wreq/
```

`nasm` is required for BoringSSL on x86_64.

## 2. Fall back to the nearest reference probe

`src/stage2/replay.rs`, in `Replay::answer`:

```rust
// before
let partner = self.vocabulary.partner(position).with_context(missing)?;
```

```rust
// after: a newer challenge build can leave every probe below the pairing
// threshold even though a nearest reference exists and the profile stored an
// answer for it. Use that instead of aborting the whole solve.
let partner = match self.vocabulary.partner(position) {
    Some(partner) => partner,
    None => {
        let candidate = self
            .vocabulary
            .candidate(position)
            .map(|candidate| candidate.reference)
            .with_context(missing)?;
        self.answers.probes.get(&candidate).map(|_| candidate).with_context(missing)?
    }
};
```

Pairing threshold itself is `MIN_PAIR_SIMILARITY = 0.35` in
`src/stage2/vocabulary.rs`; unrelated probes score at most 0.20, so lower it only
with evidence.

## Still open

One probe kind has no recognizer at all (`reference: null`, 159-char token,
46 features, `writes.fields` containing `__proto__` plus five randomized names).
Until a recognizer exists for it, roughly 4 of 6 sessions abort at that probe even
with patch 2.