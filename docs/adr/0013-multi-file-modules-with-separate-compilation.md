# Separate module visibility from physical compilation units

A directory defines a multi-file module, with subdirectories defining separate modules. Declarations default to module visibility, with explicit public and file-private access; exporting a type need not expose its fields. Initially emit independent C/object units per source file and additional units for reusable generic specializations, accepting dependency-tracking work within modules to preserve reuse without constraining source organization to one file per module.

Files within a module may mutually reference declarations. Initially reject import cycles between modules and between packages, accepting some source-organization constraints to give separately checked boundaries a clear dependency ordering.
