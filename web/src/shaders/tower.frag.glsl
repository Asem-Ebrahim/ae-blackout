uniform float uTime;
uniform float uLit;      // share of windows with light
uniform float uAlarm;    // 0 calm, 1 failing
uniform float uSeed;
uniform float uGlow;
uniform vec2 uGrid;      // window size
uniform vec3 uWarm;
uniform vec3 uHot;
uniform vec3 uEdge;
uniform vec3 uFog;
uniform float uFogNear;
uniform float uFogFar;
varying vec3 vPos;
varying vec3 vNormal;
varying vec3 vView;
varying float vSeed;

float hash(vec2 p) {
  p = fract(p * vec2(234.34, 435.345));
  p += dot(p, p + 34.23);
  return fract(p.x * p.y);
}

void main() {
  vec3 n = normalize(vNormal);
  vec3 view = normalize(vView);
  float seed = uSeed + vSeed * 91.7;
  vec3 base = mix(vec3(0.007, 0.010, 0.020), vec3(0.013, 0.019, 0.038), 0.5 + 0.5 * n.y);
  base += uEdge * 0.06 * pow(1.0 - max(dot(n, view), 0.0), 3.0);
  vec3 color = base;

  if (abs(n.y) < 0.5) {
    // Along the wall, whichever way it faces.
    float along = abs(n.x) > abs(n.z) ? vPos.z : vPos.x;
    vec2 cell = vec2(along, vPos.y) / uGrid;
    vec2 id = floor(cell) + floor(n.xz * 3.0 + 7.0) * 17.0;
    vec2 f = fract(cell);
    vec2 px = fwidth(cell);
    float window = smoothstep(0.16, 0.16 + px.x, f.x) * smoothstep(0.84, 0.84 - px.x, f.x)
                 * smoothstep(0.22, 0.22 + px.y, f.y) * smoothstep(0.78, 0.78 - px.y, f.y);
    // Far away, single windows are smaller than a pixel and become an even glow.
    window = mix(window, 0.38, smoothstep(0.35, 0.9, max(px.x, px.y)));

    float order = hash(id + seed);
    float on = smoothstep(order - 0.02, order + 0.02, uLit * 1.04 - 0.02);
    // Lights stutter before they go out.
    float edge = 1.0 - smoothstep(0.0, 0.22, abs(uLit - order));
    float stutter = step(0.35, hash(vec2(floor(uTime * 11.0), order * 57.0)));
    on *= mix(1.0, stutter, edge * step(0.03, uLit) * step(uLit, 0.97));
    float shade = 0.45 + 0.55 * hash(id * 1.7 + seed + 3.0);
    vec3 light = mix(uWarm, uHot, uAlarm * step(0.35, hash(id + seed + 9.0)));
    color += window * (on * shade * light * uGlow + vec3(0.012, 0.016, 0.03));
  }
  float far = smoothstep(uFogNear, uFogFar, length(vView));
  gl_FragColor = vec4(mix(color, uFog, far), 1.0);
  #include <colorspace_fragment>
}
