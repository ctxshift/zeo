# Start with source packages and stable logical identities

Distribute source packages with TOML manifests and lockfiles pinning dependency resolution and integrity; allow distinct resolved versions to have distinct type identities. Keep logical package/type identities stable across ordinary source edits while changing separate dependency fingerprints, accepting explicit dependency-version boundaries to preserve cache reuse. Defer a compiler-independent precompiled generic-package format.
