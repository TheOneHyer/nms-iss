# ADR-0007: Target Windows PC Steam only

- Status: Accepted
- Date: 2026-12-06
- Requirements: 1.1, 3.2, 5.1, 20.3

## Decision

The supported platform for the current plan is **64-bit Windows PC with the Steam release of No Man's Sky (Steam app 275850)**. ISS uses the native Windows MSVC Rust target and Windows game-process integration.

Consoles, macOS, native Linux/Proton as a supported runtime, non-Steam storefront builds, and controller-specific support are outside the current scope. This is a support boundary, not a claim that those environments can never work. Supporting one requires a later spec and a new platform decision after the Windows behavior is established.

## Context

The development environment, game paths, PE inspection, NMS.rs integration, save tooling, and CI are all Windows-specific. Steam's `libraryfolders.vdf` and `appmanifest_275850.acf` provide the supported discovery path, and the reference NMS.rs integration targets the Windows executable.

Trying to abstract every platform before the game interaction is understood would add untestable complexity. A narrow initial target makes the doctor, diagnostics, and safety checks concrete.

## Consequence

Documentation and issue reports should identify the supported Windows/Steam target, and CI runs on `windows-latest`. Platform-specific code stays behind the appropriate Windows gates, while pure logic remains portable where practical.

Requests for another storefront, operating system, or controller support are not silently included in existing specs. Each needs its own compatibility, packaging, and test plan, and the environment doctor must not be treated as validation for an unsupported platform.
