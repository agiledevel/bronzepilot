# 0026: License Bronzepilot under GPL-3.0

Date: 2026-12-26. Status: accepted by the owner.

## Context

The repository was public without a licence, so nobody could legally use or share it. The owner wants the application to be free for everyone, including at work, does not plan to sell it, may accept donations, and does not want others to turn it into a closed paid product.

## Decision

Bronzepilot is licensed under the GNU General Public License, version 3 only (`GPL-3.0-only`). The official text is in [LICENSE](../../LICENSE) and is installed with the application in `legal/LICENSE`. Contributions come under the same licence.

"Only" was chosen over "or later" because the copyright holder can still widen it, while a permission that was given cannot be taken back.

## Alternatives

- **Apache-2.0** allows a closed product built on this code.
- **A ban on selling**, such as the Functional Source License or the Commons Clause, is not open source. It would rule out free code signing for open source projects, make GitHub Sponsors less certain and exclude companies that accept only open source tools.
- **PolyForm Noncommercial** would exclude most operators, who run Talos for an employer.

## Compatibility of shipped components

Reviewed on 2026-12-26 against the 626 components in the [notice manifest](../../legal/third-party-manifest.json):

- MIT, ISC, BSD, Zlib, 0BSD, Unlicense, CC0-1.0, Unicode-3.0 and Apache-2.0 components can be combined with GPL version 3.
- MPL-2.0 components can be combined unless a file says that it is "Incompatible With Secondary Licenses". No source file of the 14 Rust and Go components says so. `dompurify` also offers Apache-2.0.
- `security-framework` carries the Apple Public Source License for documentation comments adapted from Apple. That licence conflicts with the GPL, but comments are not part of the built application, and the crate's code is MIT or Apache-2.0.
- The Windows application links Microsoft's WebView2 loader, which has a BSD-style licence. Its text was missing from the notices and was added with this decision. The loader comes without source code. This review treats it as a System Library in the sense of section 1 of the GPL, because it only connects the application to the WebView2 runtime of Windows.

**Not covered by this review.** The manifest lists npm, Rust and Go components only. A package can contain more:

- The AppImage also carries system libraries from the build system, among them WebKitGTK, GTK, GLib and GStreamer. Several are under the LGPL, which asks for their licence texts and source code. The DEB and RPM use the libraries of the installed system instead.
- The Go and Rust standard libraries are compiled into the programs, and the Windows installer contains the NSIS stub.

[TP07](../implementation-plan.md#tp07--final-linux-artifacts) and TP10 close these gaps before any package is public.

## Consequences

- Anyone may redistribute or sell copies, but must offer the source code and pass on the same rights.
- The source of the application is the tagged revision in this repository. Libraries that a package adds need their own source offer.
- The licence gives no right to the name Bronzepilot.
- A later change of licence needs the agreement of everyone who has contributed code.
- This is a technical review, not legal advice.

## Verification

A unit test fails when a shipped component has a licence outside the reviewed list. `pnpm notices:check-packaged` fails when a package lacks the licence text or contains a different one; it runs on the Linux DEB in the packaging workflow. The RPM and AppImage are TP07, and the macOS and Windows packages are TP10.
