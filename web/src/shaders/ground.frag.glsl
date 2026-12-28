uniform vec3 uFog;
uniform vec3 uLine;
uniform float uServed;
varying vec3 vWorld;

void main() {
  vec2 cell = vWorld.xz / 6.0;
  vec2 g = abs(fract(cell) - 0.5);
  vec2 w = fwidth(cell);
  float street = 1.0 - min(smoothstep(0.0, w.x * 1.6, 0.5 - g.x), smoothstep(0.0, w.y * 1.6, 0.5 - g.y));
  float r = length(vWorld.xz);
  vec3 color = uFog * 0.9 + uLine * street * 0.16 * (0.35 + 0.65 * uServed);
  gl_FragColor = vec4(mix(color, uFog, smoothstep(30.0, 95.0, r)), 1.0);
  #include <colorspace_fragment>
}
