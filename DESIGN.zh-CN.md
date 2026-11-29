# VideoSR 设计说明

[English](DESIGN.md) | **简体中文**

## 目标

1. 在相同硬件上达到或超过原桌面应用的性能。
2. 每个平台使用最合适的引擎，而不是照搬同一套技术栈。
3. 保持流水线本地化、依赖精简、易于打包。
4. 让推理引擎成为瓶颈，而不是帧 I/O、编码或界面。

## 为什么选择这些引擎

原应用在两个平台都使用 Real-ESRGAN ncnn（Vulkan）与 RIFE ncnn。在 Apple Silicon 上这会浪费大量性能：ncnn 通过 MoltenVK 访问 GPU，而同样的网络可以作为 CoreML ML Program 运行在神经引擎上。

因此我们采用：

- **macOS**：CoreML ML Program，FP16，输入 `ct.ImageType`、输出 `ct.TensorType`，部署目标 macOS 13。超分 sidecar 将画面分块，逐块在神经引擎（或 GPU/CPU）上推理，再按半重叠裁剪拼接。输出与 ncnn 实现高度一致（验证图案 PSNR > 50 dB）。
- **Windows 与 macOS 后备**：上游 Real-ESRGAN ncnn Vulkan 与 RIFE ncnn Vulkan。它们与原应用使用的二进制相同，因此在相同硬件上性能至少相当。

引擎随应用打包；模型是独立数据，可以在不发布新二进制的情况下替换或下载。

## 进程架构

```
┌───────────────────────────── Tauri app ─────────────────────────────┐
│  WebView (src/)                 Rust core (src-tauri/src/)          │
│  - UI state                     - commands (IPC)                    │
│  - queue rendering              - batch thread                      │
│  - i18n                         - pipeline stages                   │
│  - preview requests             - process supervision               │
│                                 - model registry / downloads        │
└───────────────┬─────────────────────────────┬───────────────────────┘
                │ Tauri events                │ child processes
                ▼                             ▼
        job-progress / done            ffmpeg, ffprobe,
        model-download / installed     realesrgan-ncnn-vulkan,
                                       rife-ncnn-vulkan,
                                       videosr-coreml
```

- 同一时间只运行一个批量任务。`BatchState` 持有原子 `running` 标志，以及包含取消标志和当前子进程 PID 的 `JobControl`。
- 每个任务在独立线程上运行。命令立即返回；进度通过 Tauri 事件推送到 WebView。
- 子进程在 Unix 上运行于独立进程组，在 Windows 上带 `CREATE_NO_WINDOW` 启动。取消时向进程组发送 `SIGTERM`/`SIGKILL`，Windows 上执行 `taskkill /T /F`。
- Windows 上会把资源目录与 `resources/win` 加到 `PATH` 前面，以便 ncnn sidecar 随附的 OpenMP 运行时 DLL 能被找到。

## 流水线阶段

`pipeline::run_job` 是带明确进度区间的直线函数：

| 阶段             | 进度   | 说明                                                           |
| ---------------- | ------ | -------------------------------------------------------------- |
| probe            | 1%     | ffprobe JSON；拒绝纯音频/封面图流                              |
| stabilize detect | 2–4%   | `vidstabdetect` 写出 `transforms.trf`                          |
| extract          | 5–15%  | PNG 序列 `frame_%08d.png`，可选 `vidstabtransform` + `unsharp` |
| upscale          | 15–70% | CoreML 或 ncnn；按原生倍数推理，必要时 Lanczos + CAS           |
| interpolate      | 70–85% | RIFE `-n 帧数*补帧倍数`，超过 1080p 时加 `-u`                  |
| merge            | 85–99% | 图像序列 + 原音频，libx264 CRF，`+faststart`                   |
| done             | 100%   | 除非保留临时帧，否则清理临时目录                               |

关键细节：

- 抽帧使用 `-start_number 0`。RIFE 输出 `00000001.png` 风格的文件名，因此 `normalize_interp_names` 会把它们重命名为流水线约定的 `frame_%08d.png` 再合成。
- 补帧使用超分后实际存在的帧数，而不是 probe 的估算值，避免末尾帧缺失或失败。
- 合成先尝试音频流复制；若源编码无法直接放入 MP4，则回退到 AAC 192k。
- 输出文件名在编码前确定，并用 `_2`、`_3` 后缀去重，保证批量任务不会覆盖已有文件或源文件。
- 基于 GAN 的超分模型会用纹理换取干净、低噪点的结果，在实拍素材上表现为皮肤被磨平。超分后 `detail_filter` 会追加 FFmpeg 的对比度自适应锐化（`cas=strength=0..0.9`），恢复局部对比度而不产生光晕。强度来自 `detail` 设置（默认 25，0 表示关闭）；预览使用同一套滤镜链，因此与最终输出一致。
- `auto` 引擎模式优先选择能原生输出目标倍数的引擎。`realesr-animevideov3` 自带原生 2x/3x 的 ncnn 权重，因此 2x/3x 走 ncnn，4x 仍优先 CoreML。固定 4x 的模型（`realesrgan-x4plus`、`realesrgan-x4plus-anime`）在 macOS 上始终使用 CoreML，之后再用 Lanczos 缩小。

## CoreML sidecar

`src-tauri/coreml/main.swift` 是一个小型 Swift CLI：

```
videosr-coreml --input <file|dir> --output <file|dir> --model <x.mlmodelc>
               [--compute all|ane|gpu|cpu] [--overlap N] [--tile N]
```

- 加载编译后的 `.mlmodelc`，读取输入图像约束来决定分块大小（v3 模型为 256，x4plus 为 512）。
- 将每个分块转换为 BGRA `CVPixelBuffer`，运行模型，把 FP16 NCHW 输出复制为 RGBA，再通过 ImageIO 写出 PNG。
- 重叠区域在相邻分块的中点切分，避免接缝与空隙。
- `rgbaBytes` 刻意不翻转 CGBitmapContext；其内存已经是首行在前。早期版本翻转后导致画面上下镜像。
- 进度以 `FRAME <i> <n>` 与 `DONE <path>` 输出。

开发期间使用的模型转换脚本不在应用构建流程中；编译好的 `.mlmodelc` 目录与模型一起提交。

## 模型与分发

`model_registry.rs` 是模型元数据的唯一来源：倍数、ncnn 目录/名称、原生倍数、CoreML 目录与分块大小、许可证与主页。默认设置为 2x + `realesrgan-x4plus`，相比动漫模型能在实拍皮肤上保留更多纹理；注册表中的 `recommended` 只控制界面徽标，不影响默认值。`Paths` 解析文件时先查用户数据目录，再查应用资源，因此下载的模型包会覆盖内置版本。

下载管理器（`models.rs`）读取 `resources/models.json`：

```json
{
  "version": 1,
  "baseUrl": "https://example.invalid/models",
  "models": [
    {
      "id": "realesrgan-x4plus",
      "files": {
        "macos-arm64": [
          { "path": "realesrgan-x4plus/realesrgan-x4plus.bin", "size": 33424520, "sha256": "..." }
        ]
      }
    }
  ]
}
```

下载使用 `.part` 临时文件、SHA-256 与大小校验、三次重试和进度事件。zip 条目通过 `enclosed_name` 解包，防止路径穿越。`baseUrl` 为空时使用内置模型并禁用下载按钮。

## 前端

- 纯 HTML/CSS/JS，从 `src/` 直接加载，无打包器或框架。
- `app.js` 维护单一 `state` 对象并据此渲染。进度事件只更新受影响的任务行（通过 `requestAnimationFrame` 合并）。
- `i18n.js` 加载扁平 JSON 词典，检测系统语言，回退到英文，并发出 `i18n:changed`。后端从不发送本地化文本：错误与阶段都是键加参数。
- 预览会抽取 720 px 帧、运行所选引擎并返回 base64 PNG。设置变化时标记预览过期，而不是继续显示旧结果。原图与超分结果的对比分割线支持指针拖动，也可用键盘调整（`role="separator"`）。
- 拖拽使用 Tauri webview 的拖放事件，并提供 HTML5 后备。

## 错误模型

`PipelineError` 携带翻译键、JSON 参数对象、可选日志尾部与取消标志。前端把键映射为本地化字符串，并在任务行/日志抽屉中显示日志尾部。模型下载错误使用相同的 `key|detail` 约定，使界面能区分配置问题与网络故障。

## 测试与质量门禁

- Rust 单元测试放在被测代码旁的 `#[cfg(test)]` 模块中，不启动 sidecar：设置归一化、预设合并、模型解析与引擎选择、文件名模板、帧重编号、ffmpeg 转义、下载校验与 zip 解包、GPU JSON 解析、错误键映射。文件系统测试使用 `tempfile`。
- Node 测试（`node --test`）在 `vm` 沙箱中加载 `i18n.js`，桩掉 `localStorage`、`navigator` 与 `fetch`，并用 `index.html`、`app.js` 与 Rust 源码中使用的键交叉检查两个语言文件。
- `npm run check`（ESLint、Prettier、Node 测试）与 `npm run check:rust`（`rustfmt --check`、`clippy -D warnings`）是本地门禁；CI 在每次 push 与 pull request 时运行相同命令。

## 打包

- Tauri sidecar 使用 target triple 命名约定：`ffmpeg-<triple>[.exe]` 等。CoreML 组件仅限 macOS，通过 `tauri.macos.conf.json` 加入。
- 模型与 `models.json` 作为 Tauri 资源打包。Windows 额外把 ncnn DLL 放在 `resources/win`。
- CI 在 `macos-14` 上构建 DMG，在 `windows-latest` 上构建 NSIS 安装包，并缓存下载的 sidecar 与 FFmpeg 构建。
- 未配置签名或公证。

## 后续工作

- 将 `models.json` 指向发布服务器，把大模型包移出安装程序。
- 在队列界面为单个任务提供输出路径覆盖（后端已支持）。
- 增加 AV1/HEVC 编码选项与硬件编码路径。
- 在真实 Windows 硬件上验证构建，并加入 Windows 自检模式。
