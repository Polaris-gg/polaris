import PolarisLink
import SwiftUI
import UIKit

/// The looks all screens share: near-black or light, with Polaris's green.
enum Look {
    static let green = tone(light: 0x118A64, dark: 0x34C08F)
    /// Behind everything.
    static let ground = tone(light: 0xFAFAFA, dark: 0x0C0D0D)
    /// Cards and fields.
    static let raised = tone(light: 0xFFFFFF, dark: 0x171919)
    static let line = Color.primary.opacity(0.1)
    static let amber = tone(light: 0xB45309, dark: 0xF5B94A)
    static let blue = tone(light: 0x2563EB, dark: 0x7AA7FF)
    static let violet = tone(light: 0x7C3AED, dark: 0xB79CFF)
    static let red = tone(light: 0xDC2626, dark: 0xFF7B72)

    static let corner: CGFloat = 14

    private static func tone(light: UInt32, dark: UInt32) -> Color {
        Color(uiColor: UIColor { traits in
            let hex = traits.userInterfaceStyle == .dark ? dark : light
            let part = { (shift: UInt32) in CGFloat((hex >> shift) & 0xFF) / 255 }
            return UIColor(red: part(16), green: part(8), blue: part(0), alpha: 1)
        })
    }
}

/// The green light at the top of a screen.
struct Glow: View {
    var body: some View {
        EllipticalGradient(colors: [Look.green.opacity(0.28), .clear], center: .top, startRadiusFraction: 0, endRadiusFraction: 0.5)
            .frame(height: 320)
            .frame(maxHeight: .infinity, alignment: .top)
            .ignoresSafeArea()
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

extension View {
    /// A box on the ground.
    func card(padding: CGFloat = 14) -> some View {
        self.padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Look.raised, in: .rect(cornerRadius: Look.corner))
            .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.line) }
    }

    /// What scrolls under the title does not show through it, as it would from iOS 26 on.
    @ViewBuilder
    func clearOfTitle() -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26, *) {
            scrollEdgeEffectStyle(.hard, for: .top)
        } else {
            self
        }
        #else
        self
        #endif
    }
}

/// The one button a screen or card is about.
struct MainButton: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(.white)
            .padding(.horizontal, 16)
            .frame(minHeight: 44)
            .background(Color(red: 0.067, green: 0.541, blue: 0.392), in: .capsule)
            .opacity(enabled ? (configuration.isPressed ? 0.8 : 1) : 0.4)
    }
}

/// Any other button.
struct SideButton: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    var color = Color.primary

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.subheadline.weight(.medium))
            .foregroundStyle(color)
            .padding(.horizontal, 16)
            .frame(minHeight: 44)
            .background(Color.primary.opacity(configuration.isPressed ? 0.12 : 0.06), in: .capsule)
            .opacity(enabled ? 1 : 0.4)
    }
}

extension Status {
    /// What it says in the list. Nothing for a thread where nothing goes on.
    var words: String? {
        switch self {
        case .idle, .unknown: nil
        case .done: "Done"
        case .working: "Working"
        case .approval: "Approval needed"
        case .input: "Question"
        case .plan: "Plan ready"
        case .failed: "Failed"
        }
    }

    var color: Color {
        switch self {
        case .idle, .unknown: .secondary
        case .done: Look.green
        case .working: Look.blue
        case .approval: Look.amber
        case .input, .plan: Look.violet
        case .failed: Look.red
        }
    }

    /// The thread's agent does not go on without the user.
    var needsUser: Bool {
        self == .approval || self == .input || self == .plan
    }
}

/// A thread's status, small, in its color.
struct StatusPill: View {
    let status: Status

    var body: some View {
        if let words = status.words {
            HStack(spacing: 5) {
                Circle().frame(width: 6, height: 6)
                Text(words).font(.caption.weight(.medium))
            }
            .foregroundStyle(status.color)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(status.color.opacity(0.12), in: .capsule)
            .fixedSize()
        }
    }
}
