// PQ BT.2020 -> sRGB extendido, conservando los valores negativos y superiores
// al blanco en la escena RGBA16F. Mantener la premultiplicación de wl_surface.
vec4 decode_pq(vec4 sample_color) {
#if defined(NO_ALPHA)
    sample_color.a = 1.0;
#endif
    if (sample_color.a <= 0.0) return vec4(0.0);
    vec3 code = clamp(sample_color.rgb / sample_color.a, 0.0, 1.0);
    vec3 p = pow(code, vec3(32.0 / 2523.0));
    vec3 wide = pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p),
                    vec3(16384.0 / 2610.0)) * (10000.0 / 203.0);
    vec3 rgb = mat3(
         1.660491, -0.124550, -0.018151,
        -0.587641,  1.132900, -0.100579,
        -0.072850, -0.008350,  1.118730
    ) * wide;
#ifndef HDR_OUTPUT
    // En una pantalla SDR comprimir las luces a partir del 70% sin cambiar el matiz.
    float peak = max(max(rgb.r, rgb.g), rgb.b);
    if (peak > 0.7) rgb *= (1.0 - 0.09 / (peak - 0.4)) / peak;
    rgb = max(rgb, 0.0);
#endif
    vec3 v = abs(rgb);
    vec3 encoded = sign(rgb) * mix(12.92 * v, 1.055 * pow(v, vec3(1.0/2.4)) - 0.055, step(0.0031308, v));
    return vec4(encoded * sample_color.a, sample_color.a);
}
