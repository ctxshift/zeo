#include <stddef.h>
#include <stdint.h>

#include "../vendor/tree-sitter/tree_sitter/api.h"

_Static_assert(sizeof(TSPoint) == 8, "TSPoint size mismatch");
_Static_assert(offsetof(TSPoint, row) == 0, "TSPoint.row offset mismatch");
_Static_assert(offsetof(TSPoint, column) == 4, "TSPoint.column offset mismatch");

_Static_assert(sizeof(TSNode) == 32, "TSNode size mismatch");
_Static_assert(offsetof(TSNode, context) == 0, "TSNode.context offset mismatch");
_Static_assert(offsetof(TSNode, id) == 16, "TSNode.id offset mismatch");
_Static_assert(offsetof(TSNode, tree) == 24, "TSNode.tree offset mismatch");

int ts_abi_layout_verified(void) {
    return 1;
}
