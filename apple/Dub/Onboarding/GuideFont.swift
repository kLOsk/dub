//
//  GuideFont.swift
//  Dub
//

import SwiftUI

/// The guide is read once, sitting down, by somebody who does not know Dub
/// yet: larger than the surface they will play on.
enum GuideFont {
    static let title = Font.system(size: 24, weight: .bold)
    static let lead = Font.system(size: 15)
    static let head = Font.system(size: 14, weight: .semibold)
    static let text = Font.system(size: 13)
}
