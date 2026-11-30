// AVFoundation's view of a (possibly truncated) recording:
//   swiftc -O tools/avcheck.swift -o <bin> && <bin> file...
import AVFoundation
import Foundation

func check(_ path: String) async {
    let asset = AVURLAsset(url: URL(fileURLWithPath: path))
    do {
        let dur = try await asset.load(.duration)
        let playable = try await asset.load(.isPlayable)
        let readable = try await asset.load(.isReadable)
        let frag = try await asset.load(.containsFragments)
        let tracks = try await asset.load(.tracks)
        var desc: [String] = []
        for t in tracks {
            let r = try await t.load(.timeRange)
            desc.append("\(t.mediaType.rawValue):\(String(format: "%.3f", r.duration.seconds))s")
        }
        var frames = 0
        var lastPTS = 0.0
        if let v = try await asset.loadTracks(withMediaType: .video).first {
            let reader = try AVAssetReader(asset: asset)
            let out = AVAssetReaderTrackOutput(track: v, outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange])
            reader.add(out)
            reader.startReading()
            while let sb = out.copyNextSampleBuffer() {
                frames += 1
                lastPTS = CMSampleBufferGetPresentationTimeStamp(sb).seconds
            }
            if reader.status == .failed { desc.append("reader error: \(reader.error?.localizedDescription ?? "?")") }
        }
        print("\(path): AVURLAsset duration=\(String(format: "%.3f", dur.seconds))s playable=\(playable) readable=\(readable) containsFragments=\(frag) tracks=[\(desc.joined(separator: ", "))] decoded_video_frames=\(frames) last_pts=\(String(format: "%.3f", lastPTS))")
    } catch {
        print("\(path): AVURLAsset FAILED: \(error.localizedDescription)")
    }
}

let paths = Array(CommandLine.arguments.dropFirst())
let sem = DispatchSemaphore(value: 0)
Task {
    for p in paths { await check(p) }
    sem.signal()
}
sem.wait()
