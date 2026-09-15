# Expose initial shared-library boundaries through C

Produce executables and static/shared libraries, using C-compatible external shared-library interfaces initially. Compile native generic code within each linked image and reuse compiled artifacts where valid, without promising a single physical specialization or shared generic global state across every image. Accept explicit binary boundaries while native ABI and cross-image runtime contracts remain limited.
