import Foundation

// Exercise both start-code formats, multiple parameter sets and hostile lengths.
let picture: [UInt8] = [0,0,0,1,103,42,0,0,1,104,13,0,0,0,1,101,0,0,3,1]
let units = AVC.units(picture)
precondition(units.map(Array.init) == [[103,42],[104,13],[101,0,0,3,1]])
precondition(AVC.units([]).isEmpty)
precondition(AVC.units([0,0,1]).isEmpty)
precondition(AVC.units([1,2,0,1,4]).isEmpty)
let framed = AVC.avcc(units)
precondition(AVC.annexB(framed, header:4) == [0,0,0,1,103,42,0,0,0,1,104,13,0,0,0,1,101,0,0,3,1])
precondition(AVC.annexB([0,0,0,2,103], header:4) == nil)
precondition(AVC.annexB([0,0,0,0], header:4) == nil)
precondition(AVC.annexB([255,255,255,255], header:4) == nil)
precondition(AVC.annexB([0,1,103], header:2) == [0,0,0,1,103])
precondition(AVC.annexB([1,103], header:1) == [0,0,0,1,103])
precondition(AVC.annexB([1,103], header:0) == nil)
precondition(AVC.annexB([], header:4) == nil)
precondition(AVC.units(Array(repeating: [0,0,1,64] as [UInt8], count: 3000).flatMap { $0 }).isEmpty)

precondition(Registration.origin(" https://VC.example.com/ ") == "https://vc.example.com")
for value in ["http://a.co", "https://a.co?token=oops", "https://a.co#t", "https://vc.example.com/users", "https://alice@a.co", "https://user:pass@a.co", "https://", "https://a.co:0"] {
    precondition(Registration.origin(value) == nil, value)
}
precondition(Registration.name("  音声テスト  ") == "音声テスト")
precondition(Registration.name(String(repeating: "あ", count: 33)) == nil)
precondition(Registration.name("a\nb") == nil)
precondition(Registration.name("  ") == nil)
print("Mac ビットストリーム / 入力検証 OK")
