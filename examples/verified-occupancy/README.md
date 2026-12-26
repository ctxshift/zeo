# Verified occupancy counter

The [source verification guide](../../docs/guides/source-verification.md) runs the
counter, checks its law with Lean, and reproduces two rejected checks. The
package has no Zeo dependencies. The law selects the standalone source file
so it can also select the deliberately wrong variant by the same logical
filename.
