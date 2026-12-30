//
//  BetaPage.swift
//  Dub
//

import SwiftUI

/// MWM Phase: the switch, then how to set it up, in the order the DJ does it.
/// The measured numbers are said plainly — 10 ms behind the hand is Phase's
/// own, and the DJ should know it before a gig.
struct BetaPage: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        PreferenceGroup("MWM Phase") {
            PreferenceSwitch(
                "Count Phase's signal",
                "With a Phase remote on a record instead of control vinyl, Dub follows the remote's own count of the record's turning, so a sample stays under your sticker through juggles, scratches and spin backs. Off, Dub reads only Phase's speed, and the sticker drifts a few milliseconds every juggle.",
                isOn: $model.phaseCountingEnabled, last: true)
        }
        PreferenceGroup("Setting it up") {
            PreferenceNote("1. Plug the Phase receiver into the Mac by USB and open Phase Manager. Check that the DVS software is Serato, its factory setting. Dub takes out the 0.56 % Phase reads fast there; in Traktor mode the sticker drifted when we juggled.")
            PreferenceNote("2. Run the receiver's two outputs into your interface's deck inputs, in place of the turntables, and switch those inputs to LINE. On PHONO the signal clips.")
            PreferenceNote("3. Put each remote on its record. The needle can stay up: Phase doesn't read the groove.")
            PreferenceNote("4. Turn this switch on, set the deck to TC, start the platter at 33 with the pitch at 0 and let it play a few seconds while the deck calibrates.")
            PreferenceNote("5. Open the deck's SIGNAL panel. VINYL reads PHASE · 33 with Counted · the sticker holds. If it says Speed only, this switch is off or the deck hasn't calibrated yet; press CALIBRATE with the record playing.")
        }
        PreferenceGroup("What to expect") {
            PreferenceNote("Phase answers your hand about 10 ms late — its own sensor and radio, the same whatever software reads it. Mixing and juggling feel like vinyl; on fast cuts you may feel it. Needle skips, dust and worn records stop mattering. Phase sends no position code, so whatever its count gains or loses stays until you recalibrate. In our tests it came back within 2 ms of the record after four minutes of juggling and spin backs. What a flat battery or a lost radio link does is not tested yet.")
        }
    }
}
