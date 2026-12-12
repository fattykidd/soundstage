# Credits and third-party code

## Skrin

Soundstage's idea, its way of reading Atmos objects, and some of its code come
from [Skrin](https://github.com/basswaves/skrin) by Basswaves, whose player shows
a film's sound objects live. Skrin is MIT licensed:

- `src/mkv.rs` is Skrin's `src-tauri/src/mkv_audio.rs`, with its file type
  swapped for `std::fs::File` and the parts Soundstage doesn't use left out.
- `src/objects.rs` is based on Skrin's `src-tauri/src/sound_objects.rs`: its
  reading of TrueHD and Dolby Digital Plus object metadata, kept close to the
  original.
- `src/dts.rs` is based on Skrin's `src-tauri/src/dts_audio.rs`: its splitting
  of DTS frames and its reading of DTS:X's heights and objects.

> MIT License
>
> Copyright (c) 2026 Basswaves
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## dca (harletty), LGPL

DTS:X is read with `dca`, from [harletty-bridge](https://github.com/harletty/harletty-bridge)
(`dca/`, commit 06c769e, 2026-11-27): a Rust port of FFmpeg's DTS decoder, with
harletty's own reading of DTS:X's height and object data. It is licensed under
the **GNU Lesser General Public License, version 2.1 or later**:
`vendor/dca/LICENSE`, and `vendor/dca/NOTICE`, which names the FFmpeg files it
was translated from and their authors. The LGPL's text is also in
[`LICENSE.LGPL-2.1.txt`](LICENSE.LGPL-2.1.txt).

It is included as source in `vendor/dca`, as Skrin includes it: unchanged, apart
from leaving out its examples, tests, fuzzing and scripts, and the `[[example]]`
entry in its `Cargo.toml`. Anyone can change it and build Soundstage with their
own copy, as the LGPL asks. Soundstage's own code stays MIT.

The layouts of DTS:X's IMAX Enhanced profiles (which feed is which object or
height) were worked out by harletty against a collection of discs, not from a
published specification. Soundstage says so on the page when it shows one.

## truehd (truehdd)

[`truehd`](https://crates.io/crates/truehd), from the truehdd project, parses
Dolby TrueHD and reads its object audio metadata. It is used unmodified, as a
library, under the **Apache License 2.0**.

## ffmpeg

The Docker image includes Debian's `ffmpeg` package, used as a separate program
to decode the sound and measure its channels. ffmpeg is licensed under the LGPL
and GPL; see [ffmpeg.org/legal.html](https://ffmpeg.org/legal.html).

## Everything else

The remaining Rust crates (axum, tokio, reqwest, serde and their dependencies)
are permissively licensed (MIT, Apache-2.0, BSD). `Cargo.lock` lists them all.
