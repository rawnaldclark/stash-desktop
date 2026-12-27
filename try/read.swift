// The words in a picture, by macOS's own text recognition: swift read.swift <picture>
import AppKit
import Vision
let image = NSImage(contentsOfFile: CommandLine.arguments[1])!
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
try VNImageRequestHandler(cgImage: image.cgImage(forProposedRect: nil, context: nil, hints: nil)!).perform([request])
for found in request.results ?? [] { print(found.topCandidates(1).first?.string ?? "") }
