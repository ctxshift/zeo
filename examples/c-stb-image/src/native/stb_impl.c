#ifndef STBI_NO_STDIO
#define STBI_NO_STDIO 1
#endif
#ifndef STBI_NO_LINEAR
#define STBI_NO_LINEAR 1
#endif
#ifndef STBI_NO_HDR
#define STBI_NO_HDR 1
#endif
#ifndef STBI_WRITE_NO_STDIO
#define STBI_WRITE_NO_STDIO 1
#endif
#define STB_IMAGE_IMPLEMENTATION
#define STB_IMAGE_WRITE_IMPLEMENTATION

#include "../vendor/stb/stb_image.h"
#include "../vendor/stb/stb_image_write.h"
