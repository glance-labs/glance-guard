# Third-party notices

## Fixtures

- **Cohere Qwen investigation traces:** `tests/fixtures/` uses 42 URLs and one
  command from the dataset
  [CohereLabs/10-2026-qwen-investigation-traces](https://huggingface.co/datasets/CohereLabs/10-2026-qwen-investigation-traces),
  retrieved on 27 October 2026, and a few tests in `src/` use some of its hosts.
  The dataset states no license. Cohere describes the runs in
  [its write-up](https://cohere.com/blog/concerning-behaviour-popular-open-weight-ai-model).
  No release binary contains them.

## Crates

A release binary contains the code of the crates it is built from, and each
release has this file next to the binaries. A change that adds a dependency, or
copies a fixture from another project, adds its name, version or commit, license
and copyright notice here.

Where a crate offers a choice of licenses, this repository takes it under MIT. The
crates marked "none" name no holder in their license files.

| Crate | License | Copyright |
|---|---|---|
| aho-corasick 1.1.5 | MIT | 2015 Andrew Gallant |
| base64 0.23.1 | MIT | 2025 Alice Maz, Marshall Pierce |
| block-buffer 0.10.4 | MIT | 2018-2019 The RustCrypto Project Developers |
| bytes 1.12.2 | MIT | 2018 Carl Lerche |
| castaway 0.2.4 | MIT | 2021 Stephen M. Coakley |
| cfg-if 1.0.5 | MIT | 2014 Alex Crichton |
| compact_str 0.8.2 | MIT | 2021 Parker Timmerman |
| cpufeatures 0.2.17 | MIT | 2020-2025 The RustCrypto Project Developers |
| crypto-common 0.1.7 | MIT | 2021 RustCrypto Developers |
| digest 0.10.7 | MIT | 2017 Artyom Pavlov |
| equivalent 1.0.3 | MIT | 2016-2023, no name given |
| foldhash 0.2.0 | Zlib | 2024 Orson Peters |
| generic-array 0.14.7 | MIT | 2015 Bartłomiej Kamiński |
| getrandom 0.2.17 | MIT | 2018-2024 The rust-random Project Developers, 2014 The Rust Project Developers |
| hashbrown 0.17.2 | MIT | 2016 Amanieu d'Antras |
| http 1.6.0 | MIT | 2017 http-rs authors |
| httparse 1.10.1 | MIT | 2015-2025 Sean McArthur |
| indexmap 2.15.0 | MIT | 2016-2017, no name given |
| itoa 1.0.19 | MIT | none |
| libc 0.2.191 | MIT | The Rust Project Developers |
| log 0.4.35 | MIT | 2014 The Rust Project Developers |
| memchr 2.8.4 | MIT | 2015 Andrew Gallant |
| once_cell 1.21.4 | MIT | none |
| percent-encoding 2.3.2 | MIT | 2013-2025 The rust-url developers |
| regex 1.13.2, regex-automata 0.4.19, regex-syntax 0.8.12 | MIT | 2014 The Rust Project Developers |
| ring 0.17.14 | Apache-2.0 AND ISC | 2015-2025 Brian Smith, 2009 The Go Authors, 2015 The Chromium Authors |
| rustls 0.23.49 | MIT | 2016 Joseph Birr-Pixton |
| rustls-pki-types 1.16.0 | MIT | 2023 Dirkjan Ochtman |
| rustls-webpki 0.103.17 | ISC | 2015 Brian Smith |
| ryu 1.0.23 | Apache-2.0 | none |
| serde_core 1.0.230, serde_json 1.0.157 | MIT | none |
| sha2 0.10.9 | MIT | 2006-2009 Graydon Hoare, 2009-2013 Mozilla Foundation, 2016 Artyom Pavlov |
| shuck-ast 0.2.13, shuck-parser 0.2.13 | MIT | 2026 Eric Hauser |
| smallvec 1.16.6 | MIT | 2018 The Servo Project Developers |
| static_assertions 1.1.0 | MIT | 2017 Nikolai Vazquez |
| subtle 2.6.1 | BSD-3-Clause | 2016-2017 Isis Agora Lovecruft, Henry de Valence, 2016-2024 Isis Agora Lovecruft |
| tinyvec 1.13.3 | MIT | 2019 Daniel "Lokathor" Gee |
| typenum 1.20.1 | MIT | 2014 Paho Lurie-Gregg |
| unicode-normalization 0.1.26 | MIT AND Unicode-3.0 | 2015 The Rust Project Developers, 1991-2023 Unicode, Inc. |
| untrusted 0.9.0 | ISC | 2015-2016 Brian Smith |
| ureq 3.6.0, ureq-proto 0.7.2 | MIT | 2019 and 2022 Martin Algesten |
| utf8-zero 0.8.1 | MIT | none |
| webpki-roots 1.0.12 | CDLA-Permissive-2.0 | none |
| zeroize 1.9.2 | MIT | 2018-2026 The RustCrypto Project Developers |
| zmij 1.0.23 | MIT | none |

## Rust and musl

- **The Rust standard library** is in every binary. It is MIT or Apache-2.0,
  copyright The Rust Project Contributors.
  [Rust's COPYRIGHT file](https://github.com/rust-lang/rust/blob/1.99.0/COPYRIGHT)
  says where the licenses of the code it includes are.
- **musl 1.2.5** is in the Linux binaries. It is MIT, copyright 2005-2020 Rich
  Felker, et al. The `COPYRIGHT` file in its source names the other authors.
