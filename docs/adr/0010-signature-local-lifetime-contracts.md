# Keep lifetime contracts visible in signatures

Infer lifetimes locally and in unambiguous signatures, requiring explicit relationships when ambiguous and on stored references where needed. Callers are checked using signatures rather than callee bodies, accepting annotations at boundaries to preserve independent checking. Lifetime parameters do not create separate machine-code specializations; exact syntax and aliasing rules remain open.
