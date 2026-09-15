# Keep started async tasks at stable addresses

Async tasks may move before execution begins but keep a stable storage address while running or suspended. This permits references into task-local storage while retaining caller-owned, heap-free tasks, accepting movement restrictions instead of requiring general movable-frame analysis initially. Permitted thread migration does not change the frame address; concrete construction and scheduling APIs remain open.
