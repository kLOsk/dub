//
//  LaunchRecordView.swift
//  Dub
//
//  The white label Daniel picked for the launch screen (2026-12-28): the
//  record Quick Scratch puts on a deck, seen up close. Core Animation turns
//  it, so it does not stutter while Dub is busy opening. No Metal:
//  the first start of a new build compiles its shaders, and that once took
//  31 s.
//

import AppKit
import SwiftUI

final class LaunchRecordView: NSView {
    /// As drawn in `tools/launch-art/label.js`, for a window of 1440 by 900.
    static let radius: CGFloat = 690
    static let labelRadius: CGFloat = 238
    private static let drawnFor = CGSize(width: 1440, height: 750)

    private let vinyl = CALayer()
    private let platter = CALayer()
    private let marker = CAShapeLayer()
    private let label = CALayer()
    private let hole = CALayer()
    private let pin = CAGradientLayer()

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        layer?.backgroundColor = NSColor(DubColor.surface0).cgColor
        for picture in [vinyl, label] {
            picture.minificationFilter = .trilinear
            picture.allowsEdgeAntialiasing = true
        }
        marker.fillColor = CGColor(srgbRed: 1, green: 180 / 255, blue: 92 / 255, alpha: 1)
        hole.backgroundColor = CGColor(srgbRed: 20 / 255, green: 16 / 255, blue: 10 / 255, alpha: 0.75)
        pin.type = .radial
        pin.colors = [(244, 245, 247), (164, 169, 177), (76, 80, 88)].map {
            CGColor(srgbRed: $0.0 / 255, green: $0.1 / 255, blue: $0.2 / 255, alpha: 1)
        }
        pin.startPoint = CGPoint(x: 0.37, y: 0.67)
        pin.endPoint = CGPoint(x: 0.89, y: 1.19)
        pin.masksToBounds = true
        for part in [marker, label] { platter.addSublayer(part) }
        for part in [vinyl, platter, hole, pin] { layer?.addSublayer(part) }
        setAccessibilityElement(false)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let k = min(bounds.width / Self.drawnFor.width, bounds.height / Self.drawnFor.height)
        let middle = CGPoint(x: bounds.midX, y: bounds.midY)
        func round(_ part: CALayer, _ radius: CGFloat, at: CGPoint) {
            part.bounds = CGRect(x: 0, y: 0, width: 2 * radius * k, height: 2 * radius * k)
            part.position = at
        }
        round(vinyl, Self.radius, at: middle)
        round(platter, Self.radius, at: middle)
        let own = CGPoint(x: platter.bounds.midX, y: platter.bounds.midY)
        round(label, Self.labelRadius, at: own)
        round(hole, 13.5, at: middle)
        round(pin, 11.5, at: middle)
        hole.cornerRadius = 13.5 * k
        pin.cornerRadius = 11.5 * k

        let inner = Self.labelRadius - 2
        let outer = Self.radius - 2
        let wedge = CGMutablePath()
        wedge.addLines(between: [
            CGPoint(x: -9.5, y: inner), CGPoint(x: -17, y: outer), CGPoint(x: 17, y: outer),
            CGPoint(x: 9.5, y: inner),
        ])
        wedge.closeSubpath()
        var place = CGAffineTransform(translationX: own.x, y: own.y).scaledBy(x: k, y: k)
        marker.path = wedge.copy(using: &place)
        marker.contentsScale = window?.backingScaleFactor ?? 2
        CATransaction.commit()
    }

    /// Pictures that take their time, for a view that need not be whole at once.
    func fetch() {
        Task { [weak self] in
            let made = await Task.detached(priority: .userInitiated) { LaunchPictures.get() }.value
            LaunchPictures.drop()
            self?.show(made)
        }
    }

    func show(_ pictures: LaunchPictures) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        vinyl.contents = pictures.record
        label.contents = pictures.label
        CATransaction.commit()
    }

    /// Clockwise, in turns from twelve.
    var turned: Double = 0 {
        didSet {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            platter.setAffineTransform(CGAffineTransform(rotationAngle: Self.angle(turned)))
            CATransaction.commit()
        }
    }

    private static func angle(_ turns: Double) -> CGFloat { CGFloat(-turns * 2 * .pi) }

    /// Round to twelve, from where `LaunchTurn` lets it go.
    func turn() {
        let steps = LaunchTurn.steps
        let whole = steps.last?.secs ?? 0
        let round = CAKeyframeAnimation(keyPath: "transform.rotation.z")
        round.values = steps.map { Self.angle($0.turns) }
        round.keyTimes = steps.map { NSNumber(value: $0.secs / whole) }
        round.timingFunctions = [
            CAMediaTimingFunction(name: .linear),
            // An even brake, exactly.
            CAMediaTimingFunction(controlPoints: 1 / 3, 2 / 3, 2 / 3, 1),
            CAMediaTimingFunction(name: .easeInEaseOut), CAMediaTimingFunction(name: .easeInEaseOut),
        ]
        round.duration = whole
        turned = 0
        platter.add(round, forKey: "turn")
    }

    /// Core Animation's too, so the decks come in smoothly.
    func fade() {
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 1
        fade.duration = LaunchTurn.fadeSecs
        fade.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        layer?.opacity = 0
        layer?.add(fade, forKey: "fade")
    }
}

/// The record at rest, or as `screen` turns it.
struct LaunchRecord: NSViewRepresentable {
    var screen: LaunchScreen?

    func makeNSView(context: Context) -> LaunchRecordView {
        let view = LaunchRecordView()
        if let screen { screen.show(view) } else { view.fetch() }
        return view
    }

    func updateNSView(_ view: LaunchRecordView, context: Context) {}
}
