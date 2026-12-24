// Half-float conversions that clang calls on CPUs without F16C. They are in compiler-rt, which a
// Windows link does not have.
#include <stdint.h>
#include <string.h>

#ifndef YTM_HALF
#define YTM_HALF(name) name
#endif

_Float16 YTM_HALF(__truncsfhf2)(float value) {
    uint32_t bits;
    memcpy(&bits, &value, sizeof bits);
    uint32_t sign = bits >> 16 & 0x8000u;
    int32_t exponent = (int32_t)(bits >> 23 & 0xffu) - 127 + 15;
    uint32_t mantissa = bits & 0x7fffffu;
    uint32_t half;
    if ((bits & 0x7fffffffu) > 0x7f800000u) {
        half = 0x7e00u | mantissa >> 13;
    } else if (exponent >= 31) {
        half = 0x7c00u;
    } else {
        uint32_t shift = 13;
        if (exponent <= 0) {
            // Subnormal: the implicit bit becomes explicit and moves right.
            mantissa |= 0x800000u;
            shift = exponent < -10 ? 25 : (uint32_t)(14 - exponent);
            exponent = 0;
        }
        half = (uint32_t)exponent << 10 | mantissa >> shift;
        uint32_t rest = mantissa & ((1u << shift) - 1u);
        uint32_t middle = 1u << (shift - 1);
        // To nearest, ties to even; a carry moves into the exponent, up to infinity.
        if (rest > middle || (rest == middle && (half & 1u))) half++;
    }
    uint16_t out = (uint16_t)(sign | half);
    _Float16 result;
    memcpy(&result, &out, sizeof result);
    return result;
}

float YTM_HALF(__extendhfsf2)(_Float16 value) {
    uint16_t half;
    memcpy(&half, &value, sizeof half);
    uint32_t sign = (uint32_t)(half & 0x8000u) << 16;
    uint32_t exponent = half >> 10 & 0x1fu;
    uint32_t mantissa = half & 0x3ffu;
    uint32_t bits;
    if (exponent == 31) {
        bits = 0x7f800000u | mantissa << 13 | (mantissa ? 0x400000u : 0u);
    } else if (exponent) {
        bits = (exponent + 112u) << 23 | mantissa << 13;
    } else if (mantissa) {
        exponent = 113;
        while (!(mantissa & 0x400u)) {
            mantissa <<= 1;
            exponent--;
        }
        bits = exponent << 23 | (mantissa & 0x3ffu) << 13;
    } else {
        bits = 0;
    }
    bits |= sign;
    float result;
    memcpy(&result, &bits, sizeof result);
    return result;
}