# Integrate C++ through a C-compatible boundary

Provide C interoperability and use C-compatible wrappers around C++ libraries. Direct integration with C++ classes, templates, and exceptions is outside the required scope, accepting wrapper work to avoid making C++ language compatibility part of the new language's compiler contract. Wrapper tooling and supported ABI details remain open.

Foreign calls require explicit safety contracts. Safe wrappers expose checked ownership and borrowing, while wrapper authors validate foreign behavior; C++ exceptions must be translated before crossing the C boundary. Importing a declaration alone does not establish its safety.
