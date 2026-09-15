# Separate borrowed runtime views from allocation and static dispatch

Runtime interface use is explicit, with borrowed data/dispatch-table references and separately requested owned storage. Fix associated types in the dynamic view; open generic/comptime methods and unknown concrete-Self operations remain explicitly static-only, and dynamic async requires an explicit task-storage contract. Associated constants do not block forming a view but require methods for runtime access; accept the restricted dynamic subset while retaining powerful static interfaces.

Static interfaces require no runtime interface dispatch or allocation. Dynamic interfaces target equivalent manual data-pointer/function-table costs, measured under equivalent safety and optimization boundaries. Eliminating indirect calls is an optional optimization, not a guarantee.
