// A lit city hides the stars. When it goes dark, they come out.
uniform vec3 uFog;
uniform vec3 uNight;
uniform float uServed;
varying vec3 vDir;

float hash(vec3 p) {
  p = fract(p * vec3(127.1, 311.7, 74.7));
  p += dot(p, p.yzx + 19.19);
  return fract((p.x + p.y) * p.z);
}

void main() {
  vec3 d = normalize(vDir);
  vec3 cell = floor(d * 130.0);
  vec3 offset = fract(d * 130.0) - 0.5;
  float star = step(0.9965, hash(cell)) * smoothstep(0.42, 0.0, length(offset)) * (0.4 + 0.6 * hash(cell + 5.0));
  float height = max(d.y, 0.0);
  vec3 color = mix(uNight, uFog, exp(-height * 7.0));
  color += vec3(0.75, 0.84, 1.0) * star * smoothstep(0.02, 0.2, height) * (1.0 - uServed) * 1.4;
  gl_FragColor = vec4(color, 1.0);
  #include <colorspace_fragment>
}
