// VideoSR CoreML upscaler sidecar.
//
// Uses an Apple Neural Engine friendly ML Program (converted from the
// Real-ESRGAN family of models) to upscale PNG frames 4x.  Frames are
// processed in tiles with overlap and stitched back together, which keeps
// peak memory bounded and matches the output of the ncnn implementation.
//
// Usage:
//   videosr-coreml --input <file|dir> --output <file|dir> --model <x.mlmodelc>
//                  [--compute all|ane|gpu|cpu] [--overlap N] [--tile N]
//
// Progress is written to stdout as `PROGRESS <done> <total>` so the Rust
// side can report accurate progress without polling the filesystem.

import Foundation
import CoreML
import CoreVideo
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

struct Options {
    var input: String = ""
    var output: String = ""
    var model: String = ""
    var compute: String = "all"
    var overlap: Int = -1
    var tile: Int = 0
}

func usage() -> Never {
    FileHandle.standardError.write(Data("""
    usage: videosr-coreml --input <file|dir> --output <file|dir> --model <x.mlmodelc> \
    [--compute all|ane|gpu|cpu] [--overlap N] [--tile N]
    """.utf8))
    exit(2)
}

func parseOptions() -> Options {
    var opts = Options()
    var args = Array(CommandLine.arguments.dropFirst())
    var i = 0
    func next(_ name: String) -> String {
        i += 1
        guard i < args.count else {
            FileHandle.standardError.write(Data("missing value for \(name)\n".utf8))
            usage()
        }
        return args[i]
    }
    while i < args.count {
        switch args[i] {
        case "-i", "--input": opts.input = next("--input")
        case "-o", "--output": opts.output = next("--output")
        case "-m", "--model": opts.model = next("--model")
        case "-c", "--compute": opts.compute = next("--compute")
        case "--overlap": opts.overlap = Int(next("--overlap")) ?? -1
        case "--tile": opts.tile = Int(next("--tile")) ?? 0
        case "-h", "--help": usage()
        default:
            FileHandle.standardError.write(Data("unknown argument: \(args[i])\n".utf8))
            usage()
        }
        i += 1
    }
    if opts.input.isEmpty || opts.output.isEmpty || opts.model.isEmpty {
        usage()
    }
    return opts
}

func log(_ message: String) {
    FileHandle.standardError.write(Data((message + "\n").utf8))
}

func fail(_ message: String) -> Never {
    log("ERROR: \(message)")
    exit(1)
}

func computeUnits(_ name: String) -> MLComputeUnits {
    switch name.lowercased() {
    case "ane", "neural", "neuralengine": return .cpuAndNeuralEngine
    case "gpu": return .cpuAndGPU
    case "cpu": return .cpuOnly
    default: return .all
    }
}

// MARK: - Image IO

func loadImage(_ path: String) -> CGImage {
    let url = URL(fileURLWithPath: path) as CFURL
    guard let src = CGImageSourceCreateWithURL(url, nil),
          let image = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
        fail("cannot read image: \(path)")
    }
    return image
}

func rgbaBytes(_ image: CGImage) -> (data: [UInt8], width: Int, height: Int) {
    let w = image.width
    let h = image.height
    var data = [UInt8](repeating: 0, count: w * h * 4)
    let space = CGColorSpaceCreateDeviceRGB()
    let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue)
    let ok = data.withUnsafeMutableBytes { raw -> Bool in
        guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h,
                                  bitsPerComponent: 8, bytesPerRow: w * 4,
                                  space: space, bitmapInfo: info.rawValue) else {
            return false
        }
        // A CGBitmapContext's memory is laid out top row first, while its
        // coordinate origin is bottom-left; drawing without an explicit flip
        // therefore leaves row 0 as the image's top row, which is what the
        // PNG writer and the model expect.
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        return true
    }
    if !ok { fail("cannot create bitmap context") }
    return (data, w, h)
}

func writePNG(_ rgba: [UInt8], width: Int, height: Int, to path: String) {
    let space = CGColorSpaceCreateDeviceRGB()
    let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue)
    guard let provider = CGDataProvider(data: Data(rgba) as CFData),
          let image = CGImage(width: width, height: height, bitsPerComponent: 8,
                              bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
                              bitmapInfo: info, provider: provider, decode: nil,
                              shouldInterpolate: false, intent: .defaultIntent) else {
        fail("cannot create output image")
    }
    let url = URL(fileURLWithPath: path) as CFURL
    guard let dest = CGImageDestinationCreateWithURL(url, UTType.png.identifier as CFString, 1, nil) else {
        fail("cannot create output file: \(path)")
    }
    // 0 = no filtering; far cheaper to encode than the default adaptive filter
    // for the large, mostly smooth frames produced by upscalers.
    let props: [CFString: Any] = [
        kCGImagePropertyPNGDictionary: [kCGImagePropertyPNGCompressionFilter: 0]
    ]
    CGImageDestinationAddImage(dest, image, props as CFDictionary)
    if !CGImageDestinationFinalize(dest) {
        fail("cannot write output image: \(path)")
    }
}

// MARK: - Upscaler

final class Upscaler {
    let model: MLModel
    let inputName: String
    let outputName: String
    let tile: Int
    let overlap: Int
    let scale = 4
    let pixelBuffer: CVPixelBuffer

    init(modelPath: String, compute: String, tileOverride: Int, overlapOverride: Int) {
        let config = MLModelConfiguration()
        config.computeUnits = computeUnits(compute)
        do {
            model = try MLModel(contentsOf: URL(fileURLWithPath: modelPath), configuration: config)
        } catch {
            fail("cannot load model \(modelPath): \(error)")
        }
        let desc = model.modelDescription
        guard let input = desc.inputDescriptionsByName.first(where: { $0.value.type == .image }) else {
            fail("model has no image input")
        }
        inputName = input.key
        guard let constraint = input.value.imageConstraint else {
            fail("model input has no image constraint")
        }
        let modelTile = Int(constraint.pixelsWide)
        tile = tileOverride > 0 ? tileOverride : modelTile
        if tile != modelTile {
            fail("tile override \(tile) does not match model tile \(modelTile)")
        }
        overlap = overlapOverride >= 0 ? overlapOverride : max(8, tile / 16)
        guard let out = desc.outputDescriptionsByName.first else {
            fail("model has no output")
        }
        outputName = out.key

        var pb: CVPixelBuffer?
        let attrs: [String: Any] = [
            kCVPixelBufferCGImageCompatibilityKey as String: true,
            kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
        ]
        let status = CVPixelBufferCreate(kCFAllocatorDefault, tile, tile,
                                         kCVPixelFormatType_32BGRA, attrs as CFDictionary, &pb)
        guard status == kCVReturnSuccess, let created = pb else {
            fail("cannot create pixel buffer")
        }
        pixelBuffer = created
    }

    private func tilePositions(length: Int) -> [Int] {
        guard length > tile else { return [0] }
        var positions: [Int] = []
        var x = 0
        while x + tile < length {
            positions.append(x)
            x += max(1, tile - overlap)
        }
        positions.append(length - tile)
        var unique: [Int] = []
        for p in positions where unique.last != p {
            unique.append(p)
        }
        return unique
    }

    func upscale(input: String, output: String) {
        let image = loadImage(input)
        let (src, width, height) = rgbaBytes(image)
        let outW = width * scale
        let outH = height * scale
        var dst = [UInt8](repeating: 0, count: outW * outH * 4)

        CVPixelBufferLockBaseAddress(pixelBuffer, [])
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, []) }
        guard let base = CVPixelBufferGetBaseAddress(pixelBuffer) else {
            fail("pixel buffer has no base address")
        }
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pixelBuffer)
        let tileW = min(tile, width)
        let tileH = min(tile, height)

        let xs = tilePositions(length: width)
        let ys = tilePositions(length: height)
        let total = xs.count * ys.count
        var done = 0

        src.withUnsafeBytes { (srcRaw: UnsafeRawBufferPointer) in
            let srcPtr = srcRaw.bindMemory(to: UInt8.self)
            for y in ys {
                for x in xs {
                    let th = min(tileH, height - y)
                    let tw = min(tileW, width - x)
                    // Fill the input tile as BGRA.  Out-of-bounds pixels stay
                    // black; the overlap hides the seam for normal sized frames.
                    for row in 0..<th {
                        let srcRow = srcPtr.baseAddress! + ((y + row) * width + x) * 4
                        let dstRow = base.advanced(by: row * bytesPerRow).assumingMemoryBound(to: UInt8.self)
                        for col in 0..<tw {
                            dstRow[col * 4 + 0] = srcRow[col * 4 + 2]
                            dstRow[col * 4 + 1] = srcRow[col * 4 + 1]
                            dstRow[col * 4 + 2] = srcRow[col * 4 + 0]
                            dstRow[col * 4 + 3] = 255
                        }
                    }

                    let feature = try! MLDictionaryFeatureProvider(dictionary: [
                        inputName: MLFeatureValue(pixelBuffer: pixelBuffer)
                    ])
                    let prediction = try! model.prediction(from: feature)
                    guard let out = prediction.featureValue(for: outputName)?.multiArrayValue else {
                        fail("model returned no multi array")
                    }

                    // Adjacent tiles split the overlap at its midpoint.  This
                    // keeps the seam away from either tile's padded border.
                    let half = overlap / 2
                    let leftCrop = x == 0 ? 0 : half
                    let rightCrop = x + tileW >= width ? 0 : half
                    let topCrop = y == 0 ? 0 : half
                    let bottomCrop = y + tileH >= height ? 0 : half
                    let copyX0 = leftCrop * scale
                    let copyX1 = (tw - rightCrop) * scale
                    let copyY0 = topCrop * scale
                    let copyY1 = (th - bottomCrop) * scale
                    if copyX1 <= copyX0 || copyY1 <= copyY0 {
                        done += 1
                        print("PROGRESS \(done) \(total)")
                        fflush(stdout)
                        continue
                    }

                    let strides = out.strides.map { $0.intValue }
                    let plane = strides.count >= 4 ? strides[1] : tile * scale * tile * scale
                    let rowStride = strides.count >= 4 ? strides[2] : tile * scale
                    let colStride = strides.count >= 4 ? strides[3] : 1

                    out.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
                        let outW = outW
                        if out.dataType == .float16 {
                            let p = raw.bindMemory(to: Float16.self)
                            for ty in copyY0..<copyY1 {
                                let srcRow = ty * rowStride
                                let dstRow = (y * scale + ty) * outW * 4
                                for tx in copyX0..<copyX1 {
                                    let idx = srcRow + tx * colStride
                                    let r = Float(p[idx])
                                    let g = Float(p[plane + idx])
                                    let b = Float(p[plane * 2 + idx])
                                    let o = dstRow + (x * scale + tx) * 4
                                    dst[o + 0] = UInt8(max(0, min(255, r * 255)))
                                    dst[o + 1] = UInt8(max(0, min(255, g * 255)))
                                    dst[o + 2] = UInt8(max(0, min(255, b * 255)))
                                    dst[o + 3] = 255
                                }
                            }
                        } else if out.dataType == .float32 {
                            let p = raw.bindMemory(to: Float32.self)
                            for ty in copyY0..<copyY1 {
                                let srcRow = ty * rowStride
                                let dstRow = (y * scale + ty) * outW * 4
                                for tx in copyX0..<copyX1 {
                                    let idx = srcRow + tx * colStride
                                    let r = p[idx]
                                    let g = p[plane + idx]
                                    let b = p[plane * 2 + idx]
                                    let o = dstRow + (x * scale + tx) * 4
                                    dst[o + 0] = UInt8(max(0, min(255, r * 255)))
                                    dst[o + 1] = UInt8(max(0, min(255, g * 255)))
                                    dst[o + 2] = UInt8(max(0, min(255, b * 255)))
                                    dst[o + 3] = 255
                                }
                            }
                        } else {
                            fail("unsupported output data type")
                        }
                    }

                    done += 1
                    print("PROGRESS \(done) \(total)")
                    fflush(stdout)
                }
            }
        }

        writePNG(dst, width: outW, height: outH, to: output)
    }
}

// MARK: - Main

let opts = parseOptions()
let upscaler = Upscaler(modelPath: opts.model, compute: opts.compute,
                        tileOverride: opts.tile, overlapOverride: opts.overlap)

var isDirectory: ObjCBool = false
guard FileManager.default.fileExists(atPath: opts.input, isDirectory: &isDirectory) else {
    fail("input not found: \(opts.input)")
}

if isDirectory.boolValue {
    let fm = FileManager.default
    let names = (try? fm.contentsOfDirectory(atPath: opts.input))?
        .filter { $0.lowercased().hasSuffix(".png") }
        .sorted() ?? []
    if names.isEmpty {
        fail("no PNG frames in \(opts.input)")
    }
    try? fm.createDirectory(atPath: opts.output, withIntermediateDirectories: true)
    for (index, name) in names.enumerated() {
        autoreleasepool {
            let inputPath = (opts.input as NSString).appendingPathComponent(name)
            let outputPath = (opts.output as NSString).appendingPathComponent(name)
            upscaler.upscale(input: inputPath, output: outputPath)
        }
        print("FRAME \(index + 1) \(names.count)")
        fflush(stdout)
    }
    print("DONE \(opts.output)")
    fflush(stdout)
} else {
    upscaler.upscale(input: opts.input, output: opts.output)
    print("DONE \(opts.output)")
    fflush(stdout)
}
