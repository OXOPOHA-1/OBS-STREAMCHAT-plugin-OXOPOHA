# Third-party components

Stream Chat is licensed under the GNU GPL v3 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)). It contains the
following third-party work, each under its own licence. The texts of all these licences are in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt), which also comes with the plugin. Both files are written by
`tools/third-party.mjs`.

## Fonts

| Component | Version | Licence | Source |
|---|---|---|---|
| Caveat | 2.000 | SIL Open Font License 1.1 ([text](web/fonts/Caveat-LICENSE.txt)) | https://github.com/googlefonts/caveat |
| Geist Mono | 1.701 | SIL Open Font License 1.1 ([text](web/fonts/GeistMono-LICENSE.txt)) | https://github.com/vercel/geist-font |
| Geologica | 1.010 | SIL Open Font License 1.1 ([text](web/fonts/Geologica-LICENSE.txt)) | https://github.com/monokromskriftforlag/geologisk |
| Golos Text | 2.005 | SIL Open Font License 1.1 ([text](web/fonts/GolosText-LICENSE.txt)) | https://github.com/googlefonts/golos-text |
| Lora | 3.008 | SIL Open Font License 1.1 ([text](web/fonts/Lora-LICENSE.txt)) | https://github.com/cyrealtype/Lora-Cyrillic |
| Monocraft | 4.2.1 | SIL Open Font License 1.1 ([text](web/fonts/Monocraft-LICENSE.txt)) | https://github.com/IdreesInc/Monocraft |
| Nunito | 3.602 | SIL Open Font License 1.1 ([text](web/fonts/Nunito-LICENSE.txt)) | https://github.com/googlefonts/nunito |
| Onest | 2.001 | SIL Open Font License 1.1 ([text](web/fonts/Onest-LICENSE.txt)) | https://github.com/googlefonts/onest |
| Rubik | 2.300 | SIL Open Font License 1.1 ([text](web/fonts/Rubik-LICENSE.txt)) | https://github.com/googlefonts/rubik |
| Sofia Sans Extra Condensed (Cyrillic changed to the Russian shapes) | 4.101 | SIL Open Font License 1.1 ([text](web/fonts/SofiaSansExtraCondensed-LICENSE.txt)) | https://github.com/lettersoup/Sofia-Sans |
| Tektur | 1.005 | SIL Open Font License 1.1 ([text](web/fonts/Tektur-LICENSE.txt)) | https://github.com/hyvyys/Tektur |
| TikTok Sans | 4.000 | SIL Open Font License 1.1 ([text](web/fonts/TikTokSans-LICENSE.txt)) | https://github.com/tiktok/TikTokSans |

## Emoji pictures

Standard emoji in chat messages are shown with Google's Noto Emoji images, loaded from
fonts.gstatic.com at run time (Apache License 2.0); they are not bundled.

## Rust libraries compiled into the plugin

| Crate | Version | Licence |
|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| alloc-no-stdlib | 3.0.0 | BSD-3-Clause |
| alloc-stdlib | 0.3.0 | BSD-3-Clause |
| arc-swap | 1.9.5 | MIT OR Apache-2.0 |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 |
| async-compression | 0.4.54 | MIT OR Apache-2.0 |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT |
| axum | 0.8.9 | MIT |
| axum-core | 0.5.6 | MIT |
| base64 | 0.23.1 | MIT OR Apache-2.0 |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| block-buffer | 0.12.1 | MIT OR Apache-2.0 |
| brotli | 9.1.3 | BSD-3-Clause AND MIT |
| brotli-decompressor | 6.4.1 | BSD-3-Clause/MIT |
| bstr | 1.14.0 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| bytes | 1.12.2 | MIT |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 |
| color | 0.3.3 | Apache-2.0 OR MIT |
| compression-codecs | 0.4.49 | MIT OR Apache-2.0 |
| compression-core | 0.4.34 | MIT OR Apache-2.0 |
| const-oid | 0.10.3 | Apache-2.0 OR MIT |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| cpufeatures | 0.3.1 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 |
| data-encoding | 2.11.1 | MIT |
| digest | 0.11.3 | MIT OR Apache-2.0 |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| etagere | 0.3.1 | MIT OR Apache-2.0 |
| euclid | 0.22.14 | MIT OR Apache-2.0 |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| fearless_simd | 1.4.0 | Apache-2.0 OR MIT |
| fearless_simd_macros | 0.1.0 | Apache-2.0 OR MIT |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| font-types | 0.12.7 | MIT OR Apache-2.0 |
| fontique | 0.14.0 | Apache-2.0 OR MIT |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 |
| futures-core | 0.3.34 | MIT OR Apache-2.0 |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 |
| futures-task | 0.3.34 | MIT OR Apache-2.0 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 |
| getrandom | 0.4.3 | MIT OR Apache-2.0 |
| gif | 0.14.2 | MIT OR Apache-2.0 |
| glifo | 0.6.0 | Apache-2.0 OR MIT |
| globset | 0.4.22 | Unlicense OR MIT |
| guillotiere | 0.7.0 | MIT/Apache-2.0 |
| harfrust | 0.16.2 | MIT |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| http | 1.6.0 | MIT OR Apache-2.0 |
| http-body | 1.1.0 | MIT |
| http-body-util | 0.1.5 | MIT |
| httparse | 1.10.1 | MIT OR Apache-2.0 |
| httpdate | 1.0.3 | MIT OR Apache-2.0 |
| hybrid-array | 0.4.15 | MIT OR Apache-2.0 |
| hyper | 1.13.0 | MIT |
| hyper-util | 0.1.21 | MIT |
| icu_collections | 2.4.0 | Unicode-3.0 |
| icu_locale_core | 2.4.0 | Unicode-3.0 |
| icu_locale_fallback | 2.4.0 | Unicode-3.0 |
| icu_locale_fallback_data | 2.4.0 | Unicode-3.0 |
| icu_normalizer | 2.4.0 | Unicode-3.0 |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 |
| icu_properties | 2.4.0 | Unicode-3.0 |
| icu_properties_data | 2.4.0 | Unicode-3.0 |
| icu_provider | 2.4.0 | Unicode-3.0 |
| icu_segmenter | 2.4.0 | Unicode-3.0 |
| icu_segmenter_data | 2.4.0 | Unicode-3.0 |
| idna | 1.1.0 | MIT OR Apache-2.0 |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT |
| image-webp | 0.2.5 | MIT OR Apache-2.0 |
| imagesize | 0.15.0 | MIT |
| indexmap | 2.14.2 | Apache-2.0 OR MIT |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| kurbo | 0.13.2 | Apache-2.0 OR MIT |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT |
| litemap | 0.8.3 | Unicode-3.0 |
| lock_api | 0.4.14 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| matchit | 0.8.4 | MIT AND BSD-3-Clause |
| memchr | 2.8.3 | Unlicense OR MIT |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 |
| mime | 0.3.18 | MIT OR Apache-2.0 |
| mime_guess | 2.0.5 | MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| mio | 1.2.5 | MIT |
| native-tls | 0.2.18 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 |
| parlance | 0.1.2 | Apache-2.0 OR MIT |
| parley | 0.14.0 | Apache-2.0 OR MIT |
| parley_data | 0.14.0 | Apache-2.0 OR MIT |
| parley_emoji | 0.14.0 | MIT |
| parley_engine | 0.14.0 | Apache-2.0 OR MIT |
| peniko | 0.6.1 | Apache-2.0 OR MIT |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT |
| png | 0.18.1 | MIT OR Apache-2.0 |
| polycool | 0.4.0 | MIT OR Apache-2.0 |
| potential_utf | 0.1.6 | Unicode-3.0 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| quick-error | 2.0.1 | MIT/Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| rand | 0.10.4 | MIT OR Apache-2.0 |
| rand_core | 0.10.1 | MIT OR Apache-2.0 |
| read-fonts | 0.47.0 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| rust-embed | 8.14.0 | MIT |
| rust-embed-impl | 8.14.0 | MIT |
| rust-embed-utils | 8.14.0 | MIT |
| rustversion | 1.0.23 | MIT OR Apache-2.0 |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 |
| same-file | 1.0.6 | Unlicense/MIT |
| schannel | 0.1.30 | MIT |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| serde | 1.0.229 | MIT OR Apache-2.0 |
| serde_core | 1.0.229 | MIT OR Apache-2.0 |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 |
| serde_json | 1.0.154 | MIT OR Apache-2.0 |
| serde_path_to_error | 0.1.20 | MIT OR Apache-2.0 |
| serde_urlencoded | 0.7.1 | MIT/Apache-2.0 |
| sha1 | 0.11.0 | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |
| skrifa | 0.50.0 | MIT OR Apache-2.0 |
| slab | 0.4.12 | MIT |
| smallvec | 1.16.6 | MIT OR Apache-2.0 |
| socket2 | 0.6.5 | MIT OR Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| sync_wrapper | 1.0.2 | Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 |
| tinystr | 0.8.5 | Unicode-3.0 |
| tokio | 1.54.1 | MIT |
| tokio-macros | 2.7.2 | MIT |
| tokio-native-tls | 0.3.1 | MIT |
| tokio-tungstenite | 0.30.0 | MIT |
| tower | 0.5.3 | MIT |
| tower-layer | 0.3.3 | MIT |
| tower-service | 0.3.3 | MIT |
| try-lock | 0.2.5 | MIT |
| tungstenite | 0.30.0 | MIT OR Apache-2.0 |
| typed-path | 0.13.0 | MIT OR Apache-2.0 |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| unicase | 2.10.0 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| url | 2.5.9 | MIT OR Apache-2.0 |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT |
| utf_types | 1.0.0 | Apache-2.0 OR MIT |
| vello_common | 0.5.0 | Apache-2.0 OR MIT |
| vello_cpu | 0.5.0 | Apache-2.0 OR MIT |
| walkdir | 2.5.1 | Unlicense/MIT |
| want | 0.3.2 | MIT |
| weezl | 0.1.12 | MIT OR Apache-2.0 |
| winapi-util | 0.1.11 | Unlicense OR MIT |
| windows | 0.62.2 | MIT OR Apache-2.0 |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 |
| windows-core | 0.62.2 | MIT OR Apache-2.0 |
| windows-future | 0.3.2 | MIT OR Apache-2.0 |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 |
| windows-result | 0.4.1 | MIT OR Apache-2.0 |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 |
| writeable | 0.6.4 | Unicode-3.0 |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT |
| zerotrie | 0.2.5 | Unicode-3.0 |
| zerovec | 0.11.9 | Unicode-3.0 |
| zerovec-derive | 0.11.7 | Unicode-3.0 |
| zip | 9.9.0 | MIT |
| zmij | 1.0.23 | MIT |
| zune-core | 0.5.5 | MIT OR Apache-2.0 OR Zlib |
| zune-jpeg | 0.5.17 | MIT OR Apache-2.0 OR Zlib |

## Rust libraries compiled into the installer

`Stream-Chat-Setup-<version>.exe` and the uninstaller it leaves on the computer also contain these, besides the
ones listed above. The window uses the fonts of Windows; none are bundled.

| Crate | Version | Licence |
|---|---|---|
| accesskit | 0.25.2 | MIT OR Apache-2.0 |
| accesskit_consumer | 0.39.3 | MIT OR Apache-2.0 |
| accesskit_windows | 0.35.3 | MIT OR Apache-2.0 |
| accesskit_winit | 0.34.3 | Apache-2.0 |
| ahash | 0.8.17 | MIT OR Apache-2.0 |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib |
| dpi | 0.1.2 | Apache-2.0 AND MIT |
| ecolor | 0.38.1 | MIT OR Apache-2.0 |
| egui | 0.38.1 | MIT OR Apache-2.0 |
| egui-winit | 0.38.1 | MIT OR Apache-2.0 |
| either | 1.19.0 | MIT OR Apache-2.0 |
| emath | 0.38.1 | MIT OR Apache-2.0 |
| epaint | 0.38.1 | MIT OR Apache-2.0 |
| harfrust | 0.15.0 | MIT |
| itertools | 0.15.0 | MIT OR Apache-2.0 |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT |
| profiling | 1.0.18 | MIT OR Apache-2.0 |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| read-fonts | 0.46.0 | MIT OR Apache-2.0 |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only |
| skrifa | 0.49.0 | MIT OR Apache-2.0 |
| smol_str | 0.2.2 | MIT OR Apache-2.0 |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 |
| tracing | 0.1.45 | MIT |
| tracing-core | 0.1.37 | MIT |
| unicode-general-category | 1.1.0 | Apache-2.0 |
| unicode-properties | 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-segmentation | 1.13.3 | MIT OR Apache-2.0 |
| uuid | 1.29.3 | Apache-2.0 OR MIT |
| vello_common | 0.4.0 | Apache-2.0 OR MIT |
| vello_cpu | 0.4.0 | Apache-2.0 OR MIT |
| web-time | 1.1.0 | MIT OR Apache-2.0 |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| winit | 0.30.13 | Apache-2.0 |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
