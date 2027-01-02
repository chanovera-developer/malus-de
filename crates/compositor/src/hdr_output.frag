#version 100
//_DEFINES_
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform highp sampler2D tex;
#endif
uniform float alpha;
uniform vec3 gains;
uniform float invert;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// Escena sRGB extendida con signo. El blanco del escritorio corresponde a 203 cd/m².
vec3 linearize(vec3 rgb) {
    vec3 v = abs(rgb);
    return sign(rgb) * mix(v / 12.92, pow((v + 0.055) / 1.055, vec3(2.4)), step(0.04045, v));
}

vec3 pq(vec3 nits) {
    vec3 y = pow(clamp(nits / 10000.0, 0.0, 1.0), vec3(2610.0 / 16384.0));
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), vec3(2523.0 / 32.0));
}

void main() {
    vec3 rgb = texture2D(tex, v_coords).rgb;
    rgb = mix(rgb, 1.0 - rgb, invert);
    vec3 wide = mat3(
        0.627404, 0.069097, 0.016391,
        0.329283, 0.919540, 0.088013,
        0.043313, 0.011363, 0.895596
    ) * linearize(rgb * gains);
    gl_FragColor = vec4(pq(wide * 203.0), 1.0) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0) gl_FragColor.g += 0.1;
#endif
}
