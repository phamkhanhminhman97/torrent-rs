#!/bin/sh
# SPDX-FileCopyrightText: 2026 The superseedr Contributors
# SPDX-License-Identifier: GPL-3.0-or-later

# Turns app/icons/icon.svg into icon.icns for the app bundle and icon.png for Tauri. Run it after
# changing the drawing. Everything it uses comes with macOS and its command line tools.
set -eu
cd "$(dirname "$0")/../app/icons"
work="$(mktemp -d)"
set="$work/icon.iconset"
mkdir "$set"
# WebKit draws it. sips reads SVG as well, but leaves out every <use>.
cat > "$work/draw.swift" << 'EOF'
import AppKit
import WebKit

final class Page: NSObject, WKNavigationDelegate {
    func webView(_ view: WKWebView, didFinish _: WKNavigation!) {
        let options = WKSnapshotConfiguration()
        options.snapshotWidth = 1024
        view.takeSnapshot(with: options) { image, error in
            guard let tiff = image?.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff),
                let png = bitmap.representation(using: .png, properties: [:])
            else { fatalError("no picture: \(String(describing: error))") }
            try! png.write(to: URL(fileURLWithPath: CommandLine.arguments[2]))
            exit(0)
        }
    }
}

let page = Page()
let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 1024, height: 1024))
view.setValue(false, forKey: "drawsBackground")
view.navigationDelegate = page
let svg = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
view.loadHTMLString("<style>body{margin:0}svg{display:block;width:1024px;height:1024px}</style>" + svg, baseURL: nil)
NSApplication.shared.setActivationPolicy(.prohibited)
NSApplication.shared.run()
EOF
swift "$work/draw.swift" icon.svg "$work/large.png"
draw() { sips -z "$1" "$1" "$work/large.png" --out "$2" > /dev/null; }
for size in 16 32 128 256 512; do
    draw "$size" "$set/icon_${size}x$size.png"
    draw "$((size * 2))" "$set/icon_${size}x$size@2x.png"
done
iconutil -c icns "$set" -o icon.icns
draw 256 icon.png
echo "drew icon.icns and icon.png"
