// swift-tools-version: 5.9
import PackageDescription

// Polaris Link for the app. `../build-link.sh` makes the library and the Swift side of it.
let package = Package(
    name: "PolarisLink",
    platforms: [.iOS(.v17)],
    products: [.library(name: "PolarisLink", targets: ["PolarisLink"])],
    targets: [
        .binaryTarget(name: "polaris_linkFFI", path: "polaris_link.xcframework"),
        .target(
            name: "PolarisLink",
            dependencies: ["polaris_linkFFI"],
            // What the Rust side uses of the system: its library cannot say so itself.
            linkerSettings: [
                .linkedFramework("Network"), .linkedFramework("Security"), .linkedFramework("SystemConfiguration"),
                .linkedLibrary("resolv"),
            ]
        ),
    ]
)
