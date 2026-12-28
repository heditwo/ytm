#ifndef UI_MASKS_H
#define UI_MASKS_H

#include <math.h>
#include <stdlib.h>

#define UI_IMAGE_MASK 0x40000000u

static const uint8_t ui_masks[] = {
#embed "../../assets/lucide/masks.bin"
};

typedef struct {
    uint32_t textures[65];
} UiMaskCache;

static uint32_t ui_upload_masks(UiGpu *gpu, uint32_t size) {
    const uint32_t count = ui_masks[0];
    const uint32_t width = size * count;
    const uint32_t pixels = width * size;
    // Each preceding strip occupies count * side² bytes.
    const uint32_t offset = 2u + count * (size - 1u) * size * (2u * size - 1u) / 6u;
    if (offset + pixels > sizeof(ui_masks)) return 0;
    uint8_t *rgba = malloc(pixels * 4u);
    if (!rgba) return 0;
    for (uint32_t i = 0; i < pixels; ++i) {
        rgba[i * 4u] = rgba[i * 4u + 1u] = rgba[i * 4u + 2u] = 255;
        rgba[i * 4u + 3u] = ui_masks[offset + i];
    }
    uint32_t id = ui_gpu_upload_image(gpu, 0, rgba, pixels * 4u, width, size);
    free(rgba);
    return id;
}

static void ui_resolve_masks(UiGpu *gpu, UiMaskCache *cache, ImageInst *images, uint32_t n, float scale) {
    const uint32_t count = ui_masks[0];
    const uint32_t max_size = ui_masks[1];
    for (uint32_t i = 0; i < n; ++i) {
        ImageInst *im = &images[i];
        if ((im->image & 0xC0000000u) != UI_IMAGE_MASK) continue;
        uint32_t index = im->image & ~UI_IMAGE_MASK;
        im->image = 0;
        if (index >= count || max_size == 0 || max_size >= 65) continue;
        float side = roundf(im->rect[2] * scale);
        if (!(side > 0) || !isfinite(side)) continue;
        uint32_t size = (uint32_t)fminf(side, (float)max_size);
        if (!cache->textures[size]) cache->textures[size] = ui_upload_masks(gpu, size);
        im->image = cache->textures[size];
        im->uv = (blood_f32x4){ (float)index / count, 0, (float)(index + 1u) / count, 1 };
        for (int axis = 0; axis < 2; ++axis) {
            float center = (im->rect[axis] + im->rect[axis + 2] * 0.5f) * scale;
            im->rect[axis] = roundf(center - side * 0.5f) / scale;
            im->rect[axis + 2] = side / scale;
        }
    }
}

#endif
