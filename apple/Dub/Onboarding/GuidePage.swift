//
//  GuidePage.swift
//  Dub
//

import SwiftUI

/// A page of the welcome guide: a picture across the top, what it is about,
/// and what there is to do.
struct GuidePage<Picture: View, Content: View>: View {
    let title: String
    let lead: String
    @ViewBuilder let picture: Picture
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            picture
                .frame(width: GuideArt.size.width, height: GuideArt.size.height)
                .background(LinearGradient(
                    colors: [DubColor.surface2, Color(hex: 0x101216)], startPoint: .top, endPoint: .bottom))
                .clipped()
            DubColor.divider.frame(height: 1)
            VStack(alignment: .leading, spacing: 6) {
                Text(title)
                    .font(GuideFont.title)
                    .foregroundStyle(DubColor.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Text(lead)
                    .font(GuideFont.lead)
                    .lineSpacing(3)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 760, alignment: .leading)
            }
            .padding(.top, 20)
            .padding(.bottom, 16)
            .padding(.horizontal, GuideFooter.edge)
            content
                .padding(.horizontal, GuideFooter.edge)
            Spacer(minLength: 0)
        }
    }
}
