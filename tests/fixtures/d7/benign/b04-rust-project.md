# imgshrink

Lossless image compression for build pipelines.

## Building

```
cargo build --release
cargo test
```

The binary lands in `target/release/imgshrink`. Run it with `--help` for options.
Every night CI runs the benchmark suite and posts the results to the wiki.
