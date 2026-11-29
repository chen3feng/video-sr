# Third-party notices

VideoSR bundles the following third-party components. Full license texts are
in `src-tauri/resources/LICENSES/` (packaged with the app).

| Component               | Version / source                                           | License                                  | Used for                                           |
| ----------------------- | ---------------------------------------------------------- | ---------------------------------------- | -------------------------------------------------- |
| FFmpeg                  | 8.1.2 (macOS, built from source), 9.1 essentials (Windows) | GPLv3 (`--enable-gpl --enable-version3`) | probing, frame extraction, encoding, stabilization |
| x264                    | Homebrew / upstream                                        | GPLv2                                    | H.264 encoding                                     |
| vid.stab                | 1.4.0                                                      | LGPL-2.1-or-later                        | camera stabilization                               |
| zlib                    | 1.3.1                                                      | zlib license                             | PNG encoding/decoding in FFmpeg                    |
| Real-ESRGAN ncnn Vulkan | v0.2.5.0                                                   | BSD-3-Clause                             | super-resolution                                   |
| Real-ESRGAN models      | x4plus, x4plus-anime, animevideov3                         | BSD-3-Clause                             | super-resolution weights                           |
| RIFE ncnn Vulkan        | 2022-10-29                                                 | MIT                                      | frame interpolation                                |
| RIFE v4.6 model         | upstream                                                   | MIT                                      | interpolation weights                              |
| Tauri                   | 2.x                                                        | Apache-2.0 / MIT                         | desktop shell                                      |
| Rust crates             | see `Cargo.lock`                                           | various permissive licenses              | backend                                            |

## Notes

- The macOS FFmpeg binary is statically linked with GPL x264 and LGPL
  vid.stab. Distributing it triggers the GPLv3 and LGPL obligations. This
  project is intended for local use; if you redistribute a build, provide the
  corresponding source and license notices.
- The CoreML model files were converted from the Real-ESRGAN weights. The
  Real-ESRGAN project and its weights are BSD-3-Clause.
- RIFE and its model are MIT licensed.
- The ncnn Vulkan binaries are unmodified upstream releases.

## License texts

- `LICENSES/FFmpeg-GPLv3.txt`
- `LICENSES/x264-GPLv2.txt`
- `LICENSES/LGPL-2.1.txt` (vid.stab)
- `LICENSES/zlib.txt`
- `LICENSES/Real-ESRGAN-BSD-3-Clause.txt`
- `LICENSES/RIFE-MIT.txt`
