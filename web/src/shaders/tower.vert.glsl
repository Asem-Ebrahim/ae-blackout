varying vec3 vPos;
varying vec3 vNormal;
varying vec3 vView;
varying float vSeed;
attribute float seed;

void main() {
  vec4 local = vec4(position, 1.0);
  vec3 n = normal;
  // Windows keep their size on every building, so scale is applied before they are drawn.
  #ifdef USE_INSTANCING
    vec3 size = vec3(length(instanceMatrix[0].xyz), length(instanceMatrix[1].xyz), length(instanceMatrix[2].xyz));
    vPos = position * size;
    local = instanceMatrix * local;
    vSeed = seed;
  #else
    vPos = position;
    vSeed = 0.0;
  #endif
  vec4 world = modelMatrix * local;
  vNormal = normalize(mat3(modelMatrix) * n);
  vView = cameraPosition - world.xyz;
  gl_Position = projectionMatrix * viewMatrix * world;
}
