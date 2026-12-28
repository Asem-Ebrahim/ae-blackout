// Requests as streaks of light. Every streak that turns red is a share of failed requests.
uniform float uTravel;
uniform float uLength;
uniform float uAmount;
uniform float uFail;
uniform vec3 uCool;
uniform vec3 uHot;
uniform float uFogFar;
varying vec2 vUv;
varying float vDepth;

float hash(float n) { return fract(sin(n * 127.1) * 43758.5453); }

void main() {
  float across = abs(vUv.y - 0.5) * 2.0;
  float light = 0.0;
  vec3 color = vec3(0.0);
  for (int lane = 0; lane < 3; lane++) {
    float l = float(lane);
    float s = vUv.x * uLength * 0.42 - uTravel * (1.0 + l * 0.23) + l * 7.3;
    float id = floor(s) + l * 311.0;
    float f = fract(s);
    float here = step(hash(id), uAmount);
    float head = smoothstep(0.0, 0.7, f) * smoothstep(1.0, 0.93, f);
    float y = (vUv.y - 0.5) * 2.0 - (l - 1.0) * 0.52;
    float width = exp(-y * y * 46.0);
    float bad = step(hash(id + 0.5), uFail);
    // A failed request burns out before it arrives.
    head *= mix(1.0, smoothstep(0.98, 0.7, vUv.x), bad);
    color += mix(uCool, uHot, bad) * here * head * width * 2.2;
  }
  color += uCool * 0.055 * (1.0 - smoothstep(0.75, 1.0, across));
  color += uCool * 0.10 * smoothstep(0.86, 0.95, across) * smoothstep(1.0, 0.95, across);
  light = max(max(color.r, color.g), color.b);
  float ends = smoothstep(0.0, 0.04, vUv.x) * smoothstep(1.0, 0.96, vUv.x);
  gl_FragColor = vec4(color * ends * (1.0 - smoothstep(uFogFar * 0.6, uFogFar, vDepth)), light);
  #include <colorspace_fragment>
}
