// Work in the same sRGB range as the SDR versions. Normalize by the pixel's peak
// before grading, then restore the peak in linear light so highlights can exceed 1.
#pragma once
#if BUFFER_COLOR_SPACE == 2
float3 GradeFinite(float3 rgb)
{
    float3 clean = isnan(rgb) ? float3(0.0, 0.0, 0.0) : rgb;
    return clamp(clean, -65504.0, 65504.0);
}

float GradePeak(float3 rgb) { return max(1.0, max(rgb.r, max(rgb.g, rgb.b))); }

float3 GradeInput(float3 rgb)
{
    float3 safe = GradeFinite(rgb);
    float3 v = max(safe, 0.0) / GradePeak(safe);
    return lerp(v * 12.92, 1.055 * pow(max(v, 0.0031308), 1.0 / 2.4) - 0.055, step(0.0031308, v));
}

float3 GradeOutput(float3 graded, float3 original)
{
    float3 safeGraded = GradeFinite(graded);
    float3 safeOriginal = GradeFinite(original);
    float3 decoded = lerp(safeGraded / 12.92, pow((max(safeGraded, 0.04045) + 0.055) / 1.055, 2.4), step(0.04045, safeGraded));
    return decoded * GradePeak(safeOriginal) + min(safeOriginal, 0.0);
}
#else
float3 GradeInput(float3 rgb) { return rgb; }
float3 GradeOutput(float3 graded, float3 original) { return graded; }
#endif
