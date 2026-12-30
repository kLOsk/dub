//
//  BrowsingPage.swift
//  Dub
//

import SwiftUI

/// How the library looks, what goes with the track playing, and the tempo
/// range songs are read in.
struct BrowsingPage: View {
    @ObservedObject var model: WaveformAppModel
    /// The Matching window lives on the library model.
    @ObservedObject var library: LibraryAppModel
    @Stored(PerformanceView.browseModeKey) private var browseMode = false
    @Stored(LibraryRowLayout.textSizeKey) private var textSize = LibraryRowLayout.defaultTextSize

    var body: some View {
        look
        matching
        // Daniel, 2026-11-19: half, double and "three-quarter" tempos on a
        // newly added library. The octave is the DJ's to set, as in Traktor;
        // the genre only overrides it where it names one.
        PreferenceGroup("Tempo") {
            PreferenceStepper(
                "Tempo range",
                "A beat can be counted at half or double speed: 70 or 140, 87 or 174. Dub reads every song inside one range, so the two never trade places. A genre that settles it has its own: drum & bass 100–200, dubstep 88–176, hip-hop 68–136, reggae and dub 60–120.",
                value: Self.rangeLabel(model.tempoRangeLow), last: true, onStep: stepRange)
            PreferenceNote("It counts for songs analysed from now on. To change one you have, right-click its BPM on the deck for 2× or ½.")
        }
    }

    private var look: some View {
        PreferenceGroup("The library") {
            PreferenceStepper(
                "Text size", "How big track and playlist names are. The rows grow with them.",
                value: "\(Int(textSize)) pt"
            ) { step in
                textSize = Self.moved(textSize, by: Double(step), in: LibraryRowLayout.textSizeRange)
            }
            PreferenceSwitch(
                "Browse mode",
                "In Performance. Click anywhere in the library and it slides up over the deck controls, to just under the track overviews, so you see more of the crate. Loading a track onto a deck, or clicking outside the library, slides it back down.",
                isOn: $browseMode, last: true)
        }
    }

    private var matching: some View {
        PreferenceGroup("What goes with the track playing") {
            PreferenceSwitch(
                "Suggest a matching track",
                "In Performance, the playing deck names a track from the Matching crate: the same genre first, and none you have played tonight. Click it to find that track in the library.",
                isOn: $model.matchSuggestionEnabled)
            PreferenceStepper(
                "Tempo", "How far a track's BPM may be from the playing one, either side.",
                value: "± \(LibraryView.bpmFormat(library.matchWindow.bpm)) BPM"
            ) { step in
                library.matchWindow.bpm = Self.moved(
                    library.matchWindow.bpm, by: 0.5 * Double(step), in: MatchWindow.bpmRange)
            }
            PreferenceStepper(
                "Key",
                "Steps round the Camelot wheel. 0: the same key only. 1: a step either way, and the relative major or minor.",
                value: Self.keyStepsLabel(library.matchWindow.keySteps)
            ) { step in
                library.matchWindow.keySteps = Self.moved(
                    library.matchWindow.keySteps, by: step, in: MatchWindow.keyStepsRange)
            }
            PreferenceSwitch(
                "Half and double time",
                "Also match a track at half or double the tempo: an 87 BPM track beside a 174 one.",
                isOn: $library.matchWindow.halfDouble)
            PreferenceSwitch(
                "Match the pitched tempo",
                "Match the tempo the deck plays at now, with your platter's pitch on it. Off, Dub goes by the playing track's own BPM.",
                isOn: $library.matchWindow.followPitch, last: true)
        }
    }

    static func moved<Value: Comparable & AdditiveArithmetic>(
        _ value: Value, by step: Value, in range: ClosedRange<Value>
    ) -> Value {
        min(max(value + step, range.lowerBound), range.upperBound)
    }

    static func rangeLabel(_ low: Double) -> String {
        "\(Int(low))–\(Int(low * 2)) BPM"
    }

    static func keyStepsLabel(_ steps: Int) -> String {
        steps == 0 ? "Same key" : "± \(steps) step\(steps == 1 ? "" : "s")"
    }

    /// Move the tempo range one choice down or up, stopping at the ends.
    private func stepRange(_ step: Int) {
        let choices = WaveformAppModel.tempoRangeChoices
        let now = choices.firstIndex(of: model.tempoRangeLow) ?? 2
        model.setTempoRangeLow(choices[Self.moved(now, by: step, in: 0...choices.count - 1)])
    }
}
