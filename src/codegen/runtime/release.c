static inline void zeo_release(zeo_buffer buffer) {
    if (buffer.allocator == NULL) free(buffer.data);
    else buffer.allocator->used = false;
}
