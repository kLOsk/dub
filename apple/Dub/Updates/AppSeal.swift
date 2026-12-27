//
//  AppSeal.swift
//  Dub
//
//  Whether an app is a Dub we made. Apple gives each developer a
//  certificate, and the signature made with it breaks when a single file
//  in the app is changed. Dub installs only what carries the certificate
//  of the same team as the Dub that is running, so a release swapped for
//  another on the way, or by somebody in our GitHub account, is refused.
//

import Foundation
import Security

struct AppSeal: Sendable {
    /// The rule an app has to meet, in Apple's requirement language.
    let rule: String

    /// Apple's certificate for apps given out outside the App Store
    /// (the two numbers), Dub's name, and this team.
    static func developerID(team: String, bundleID: String = dub) -> AppSeal {
        AppSeal(rule: """
            anchor apple generic and identifier "\(bundleID)" \
            and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
            and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
            and certificate leaf[subject.OU] = "\(team)"
            """)
    }

    static let dub = "com.klos.dub"

    /// What a new version has to carry; `nil` for a Dub somebody built, or
    /// a release from before we had a certificate. Those know of no team to
    /// compare with and never replace themselves.
    static let ofThisBuild: AppSeal? = {
        #if DEBUG
        // A trial's "new version" is signed by nobody in particular. A
        // release has no such door.
        return UpdateSource.trial == nil ? nil : AppSeal(rule: "identifier \"\(dub)\"")
        #else
        guard let team = ownTeam() else { return nil }
        let seal = developerID(team: team)
        return seal.fits(Bundle.main.bundleURL) ? seal : nil
        #endif
    }()

    /// Every file, every processor's half, nothing pointing out of the app.
    func fits(_ app: URL) -> Bool {
        var code: SecStaticCode?
        var requirement: SecRequirement?
        guard SecStaticCodeCreateWithPath(app as CFURL, SecCSFlags(), &code) == errSecSuccess,
              SecRequirementCreateWithString(rule as CFString, SecCSFlags(), &requirement) == errSecSuccess,
              let code, let requirement
        else { return false }
        let everything = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSCheckNestedCode
            | kSecCSStrictValidate | kSecCSRestrictSymlinks)
        return SecStaticCodeCheckValidity(code, everything, requirement) == errSecSuccess
    }

    static func ownTeam() -> String? {
        var running: SecCode?
        var code: SecStaticCode?
        var facts: CFDictionary?
        guard SecCodeCopySelf(SecCSFlags(), &running) == errSecSuccess, let running,
              SecCodeCopyStaticCode(running, SecCSFlags(), &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(
                code, SecCSFlags(rawValue: kSecCSSigningInformation), &facts) == errSecSuccess
        else { return nil }
        let team = (facts as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String
        // It goes into the rule as it stands.
        return team.flatMap { $0.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) } ? $0 : nil }
    }
}
