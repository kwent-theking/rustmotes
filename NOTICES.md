# Notices

Rustmotes is a mod that supports Emotecraft. It isn't made by the Emotecraft team.

Rustmotes is free software under the GNU General Public License, version 3 ([LICENSE](LICENSE)).

## Emotecraft

https://github.com/KosmX/emotes, GNU General Public License, version 3.

By KosmX, maintained by dima_dencep and ZigyTheBird. Rustmotes' messages to servers, its emote wheel and
menus follow Emotecraft's. The emotes in `src/emotes` (except `cat.json`), their icons and the texts in
`assets/rustmotes/lang` are Emotecraft's, with emotes by Kale Ko, KosmX, ZigyTheBird, BoBkiNN and the
authors each file names. The songs that three of them have in Emotecraft are left out.

## PlayerAnimationLibrary

https://github.com/ZigyTheBird/PlayerAnimationLibrary. Playing an emote in `src/anim` follows this library.

    MIT License

    Copyright (c) 2025 ZigyTheBird

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.


Parts of the library carry these notices of their own, under the same license text:

- Copyright (c) 2022 KosmX
- Copyright (c) 2024 GeckoLib (its easings)
- Copyright (c) 2015 Boris Chumichev (the `step` easing)

## Crates

These crates are built into the mod, under the licenses named:

- [jxl-oxide](https://github.com/tirr-c/jxl-oxide) by Wonwoo Choi, with its parts (`jxl-*`), and
  [tracing](https://github.com/tokio-rs/tracing) (Copyright (c) 2019 Tokio Contributors): the MIT License, whose
  text stands above. jxl-oxide reads the JPEG XL images Emotecraft sends.
- [bytemuck](https://github.com/Lokathor/bytemuck) by Lokathor and
  [pin-project-lite](https://github.com/taiki-e/pin-project-lite) by Taiki Endo: the MIT License.
- [brotli-decompressor](https://github.com/dropbox/rust-brotli-decompressor), alloc-stdlib and alloc-no-stdlib:
  the license below.

    Copyright (c) 2016 Dropbox, Inc.
    All rights reserved.

    Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

    1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

    2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

    3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

    THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## opuscule

https://github.com/bryal/opuscule, version 0.2.2, unchanged. It decodes the songs of emotes. Copyright (c) 2026
Jojo, under the [Mozilla Public License, version 2.0](https://mozilla.org/MPL/2.0/). Its source is at the address above
and on https://crates.io/crates/opuscule.

It follows [libopus](https://gitlab.xiph.org/xiph/opus), which carries this notice:

    Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
                        Jean-Marc Valin, Timothy B. Terriberry,
                        CSIRO, Gregory Maxwell, Mark Borgerding,
                        Erik de Castro Lopo, Mozilla, Amazon

    Redistribution and use in source and binary forms, with or without
    modification, are permitted provided that the following conditions
    are met:

    - Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.

    - Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in the
    documentation and/or other materials provided with the distribution.

    - Neither the name of Internet Society, IETF or IETF Trust, nor the
    names of specific contributors, may be used to endorse or promote
    products derived from this software without specific prior written
    permission.

    THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
    ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
    LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
    A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER
    OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
    EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
    PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
    PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
    LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
    NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
    SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

    Opus is subject to the royalty-free patent licenses which are
    specified at:

    Xiph.Org Foundation:
    https://datatracker.ietf.org/ipr/1524/

    Microsoft Corporation:
    https://datatracker.ietf.org/ipr/1914/

    Broadcom Corporation:
    https://datatracker.ietf.org/ipr/1526/
