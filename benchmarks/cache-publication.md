# Rebuildable cache publication

## Windows measurement

The [focused report](results/cache-publication-windows.json) compares the same
frozen inputs on September 16, 2026, after native batching and before/after the
cache publication change. Debug cold compilation fell from 14.122 to 6.539
seconds for the parser and from 97.998 to 45.867 seconds for containers. Both
outputs passed their runtime correctness checks. Each cold result is one sample.
The parser's three private-edit samples had medians of 2.499 seconds before and
2.407 seconds after; the two-second target remains unmet. These are focused
measurements, not full-corpus acceptance or a confidence claim.

## Publication and recovery

Zeo publishes cache entries through a sibling temporary file and atomic rename.
It writes the complete bytes and preserves native artifact permissions before
replacement. Cache reuse still checks source/toolchain identities and artifact
digests; an absent or damaged entry is rebuilt. Requested executable/library
outputs and import-library rollback retain their existing synchronization.

This follows established compiler-cache practice:

- LLVM's COFF ThinLTO uses its local cache, whose stream commit publishes through
  `TempFile::keep`; that path renames and closes without a per-entry `fsync`.
  [COFF cache use](https://github.com/llvm/llvm-project/blob/3892d6e6a1c538aab3ab3646bc162ae37bc0e64a/lld/COFF/LTO.cpp#L190-L210),
  [cache commit](https://github.com/llvm/llvm-project/blob/3892d6e6a1c538aab3ab3646bc162ae37bc0e64a/llvm/lib/Support/Caching.cpp#L83-L131),
  [temporary-file publication](https://github.com/llvm/llvm-project/blob/3892d6e6a1c538aab3ab3646bc162ae37bc0e64a/llvm/lib/Support/Path.cpp#L1213-L1259).
- ccache writes entries through `AtomicFile`, checks closing the file, then
  renames it. Its stream flush is distinct from forcing data to disk. It also
  verifies entry checksums.
  [local cache](https://github.com/ccache/ccache/blob/3c6ef19dac904d08abb1adfc75b22309d63390ca/src/ccache/storage/local/localstorage.cpp#L499-L523),
  [atomic file](https://github.com/ccache/ccache/blob/3c6ef19dac904d08abb1adfc75b22309d63390ca/src/ccache/core/atomicfile.cpp#L76-L102),
  [checksum verification](https://github.com/ccache/ccache/blob/3c6ef19dac904d08abb1adfc75b22309d63390ca/src/ccache/core/cacheentry.cpp#L222-L236).

Cache loss after a crash may cost a rebuild. Atomic replacement and cache
validation are preserved; the cache does not promise durable storage across
power loss. This distinction also avoids overstating the previous output
guarantee: syncing a file before rename alone does not guarantee persistence of
the renamed directory entry on every filesystem.

Regression coverage checks malformed checked-program JSON, incorrect program
checksums, missing/mismatched object digest files, corrupt objects, changed
inputs and cache relocation. Existing publication-failure and locked-DLL tests
cover preservation of requested outputs and import-library rollback.
