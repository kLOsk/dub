//
//  LaunchSplashOverlay.swift
//  Dub
//
//  Over the whole window while Dub opens: the white label, turning
//  (`LaunchScreen` says when it goes round and when it is gone).
//

import SwiftUI

struct LaunchSplashOverlay: View {
    let screen: LaunchScreen

    var body: some View {
        LaunchRecord(screen: screen)
            .ignoresSafeArea()
            .accessibilityHidden(true)
    }
}
