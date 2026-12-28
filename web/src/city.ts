import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { arrange } from './layout';
import groundFrag from './shaders/ground.frag.glsl';
import roadFrag from './shaders/road.frag.glsl';
import roadVert from './shaders/road.vert.glsl';
import skyFrag from './shaders/sky.frag.glsl';
import towerFrag from './shaders/tower.frag.glsl';
import towerVert from './shaders/tower.vert.glsl';
import type { Role, System, Timeline } from './types';

const NIGHT = new THREE.Color('#05070d');
/** The haze over the city. It glows as long as the lights are on. */
const FOG = NIGHT.clone();
const COOL = new THREE.Color('#4f7cff');
const WARM = new THREE.Color('#ffb95a');
const HOT = new THREE.Color('#ff3b2e');
const FOG_FAR = 150;

interface Building {
  group: THREE.Group;
  tower: THREE.ShaderMaterial;
  beacon: THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>;
  queue: THREE.InstancedMesh;
  halo: THREE.MeshBasicMaterial;
  top: number;
  label: HTMLButtonElement;
  state: HTMLSpanElement;
  size: [number, number];
  lit: number;
  alarm: number;
}
interface Road { material: THREE.ShaderMaterial; travel: number }

const QUEUE_PLATES = 24;
const seeded = (n: number) => {
  let s = n;
  return () => ((s = (s * 16807) % 2147483647) / 2147483647);
};

/** The parts of a building, by what the service does. */
function shape(role: Role, workers: number): { parts: THREE.BufferGeometry[]; top: number } {
  const box = (w: number, h: number, d: number, x = 0, y = 0, z = 0) => new THREE.BoxGeometry(w, h, d).translate(x, y + h / 2, z);
  const tall = Math.min(3, Math.log10(Math.max(workers, 1)));
  switch (role) {
    case 'proxy': return { parts: [box(1.5, 6.4, 2.6, 0, 0, -3), box(1.5, 6.4, 2.6, 0, 0, 3), box(1.9, 1.7, 9.4, 0, 6.4)], top: 8.1 };
    case 'database': {
      const disc = (y: number) => new THREE.CylinderGeometry(2.6, 2.6, 1.9, 40).translate(0, y + 0.95, 0);
      return { parts: [disc(0), disc(2.2), disc(4.4)], top: 6.3 };
    }
    case 'cache': return { parts: [box(4.2, 1.5, 4.2), box(0.5, 1.5, 4.2, -1.5, 1.5), box(0.5, 1.5, 4.2, 0, 1.5), box(0.5, 1.5, 4.2, 1.5, 1.5)], top: 3 };
    case 'queue': return { parts: [box(6.5, 2.2, 2.6), box(5.4, 0.7, 1.6, 0, 2.2)], top: 2.9 };
    default: {
      const h = 4.5 + tall * 2.1;
      return { parts: [box(3, h, 3), box(2.1, h * 0.3, 2.1, 0, h), box(0.12, 1.6, 0.12, 0, h * 1.3)], top: h * 1.3 + 0.4 };
    }
  }
}

export class City {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(38, 1, 0.5, 400);
  private controls: OrbitControls;
  private composer: EffectComposer;
  private bloom: UnrealBloomPass;
  private content = new THREE.Group();
  private buildings: Building[] = [];
  private roads: Road[] = [];
  private arrivals: Road[] = [];
  private homes!: THREE.ShaderMaterial;
  private ground!: THREE.ShaderMaterial;
  private sky!: THREE.ShaderMaterial;
  private system: System | null = null;
  private served = 1;
  private timer = new THREE.Timer();
  private calm = matchMedia('(prefers-reduced-motion: reduce)');
  onPick: (service: number) => void = () => {};
  /** Called every frame and tells which moment of the run to show. */
  onFrame: (delta: number) => { run: Timeline | null; step: number } = () => ({ run: null, step: 0 });

  constructor(private canvas: HTMLCanvasElement, private labels: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: false, powerPreference: 'high-performance' });
    this.scene.background = NIGHT;
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enableDamping = true;
    this.controls.enablePan = false;
    this.controls.maxPolarAngle = 1.42;
    this.controls.minDistance = 16;
    this.controls.maxDistance = 95;
    // On a touch screen one finger scrolls the page, and two turn the city.
    if (matchMedia('(pointer: coarse)').matches) {
      canvas.style.touchAction = 'pan-y';
      this.controls.enableZoom = false;
    }
    this.controls.autoRotate = !this.calm.matches;
    this.controls.autoRotateSpeed = 0.28;
    this.controls.addEventListener('start', () => (this.controls.autoRotate = false));
    this.composer = new EffectComposer(this.renderer, new THREE.WebGLRenderTarget(1, 1, { type: THREE.HalfFloatType, samples: 4 }));
    this.composer.addPass(new RenderPass(this.scene, this.camera));
    this.bloom = new UnrealBloomPass(new THREE.Vector2(1, 1), 0.62, 0.55, 0.3);
    this.composer.addPass(this.bloom);
    this.composer.addPass(new OutputPass());
    this.scene.add(this.content);
    this.surroundings();
    new ResizeObserver(() => this.resize()).observe(canvas.parentElement!);
    this.resize();
    this.renderer.setAnimationLoop((t) => this.frame(t));
  }

  private towerMaterial(seed: number, glow: number, grid: [number, number]): THREE.ShaderMaterial {
    return new THREE.ShaderMaterial({
      vertexShader: towerVert,
      fragmentShader: towerFrag,
      uniforms: {
        uTime: { value: 0 }, uLit: { value: 0.8 }, uAlarm: { value: 0 }, uSeed: { value: seed }, uGlow: { value: glow },
        uGrid: { value: new THREE.Vector2(...grid) }, uWarm: { value: WARM }, uHot: { value: HOT }, uEdge: { value: COOL },
        uFog: { value: FOG }, uFogNear: { value: 45 }, uFogFar: { value: FOG_FAR },
      },
    });
  }

  /** Everybody else's homes. Their lights are the visitors that get an answer. */
  private surroundings(): void {
    const random = seeded(4711);
    const spots: [number, number, number, number, number][] = [];
    for (let x = -96; x <= 96; x += 6) {
      for (let z = -96; z <= 96; z += 6) {
        const r = Math.hypot(x, z);
        if (r > 100 || (Math.abs(x) < 34 && Math.abs(z) < 21) || random() < 0.16) continue;
        const h = 1.4 + random() ** 2.4 * (4 + Math.min(r, 80) * 0.17);
        spots.push([x + 3 + random() - 0.5, z + 3 + random() - 0.5, h, 2.4 + random() * 2, 2.4 + random() * 2]);
      }
    }
    const geometry = new THREE.BoxGeometry(1, 1, 1).translate(0, 0.5, 0);
    geometry.setAttribute('seed', new THREE.InstancedBufferAttribute(Float32Array.from(spots, () => random()), 1));
    this.homes = this.towerMaterial(1, 1.25, [0.42, 0.5]);
    const homes = new THREE.InstancedMesh(geometry, this.homes, spots.length);
    const m = new THREE.Matrix4();
    spots.forEach(([x, z, h, w, d], i) => homes.setMatrixAt(i, m.makeScale(w, h, d).setPosition(x, 0, z)));
    homes.frustumCulled = false;
    this.scene.add(homes);

    this.ground = new THREE.ShaderMaterial({
      vertexShader: 'varying vec3 vWorld; void main() { vec4 w = modelMatrix * vec4(position, 1.0); vWorld = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }',
      fragmentShader: groundFrag,
      uniforms: { uFog: { value: FOG }, uLine: { value: COOL }, uServed: { value: 1 } },
    });
    const plane = new THREE.Mesh(new THREE.PlaneGeometry(1400, 1400).rotateX(-Math.PI / 2), this.ground);
    plane.position.y = -0.02;
    this.scene.add(plane);

    this.sky = new THREE.ShaderMaterial({
      vertexShader: 'varying vec3 vDir; void main() { vDir = position; vec4 p = projectionMatrix * mat4(mat3(viewMatrix)) * vec4(position, 1.0); gl_Position = p.xyww; }',
      fragmentShader: skyFrag, side: THREE.BackSide, depthWrite: false,
      uniforms: { uFog: { value: FOG }, uNight: { value: NIGHT }, uServed: { value: 1 } },
    });
    const dome = new THREE.Mesh(new THREE.SphereGeometry(1, 32, 16), this.sky);
    dome.frustumCulled = false;
    this.scene.add(dome);
  }

  private road(from: THREE.Vector3, to: THREE.Vector3, bend: number): Road {
    const middle = from.clone().lerp(to, 0.5);
    middle.z += bend;
    const curve = new THREE.QuadraticBezierCurve3(from, middle, to);
    const n = 48, width = 0.62;
    const position: number[] = [], uv: number[] = [], index: number[] = [];
    for (let i = 0; i <= n; i++) {
      const p = curve.getPoint(i / n), t = curve.getTangent(i / n);
      for (const side of [-1, 1]) {
        position.push(p.x - t.z * width * side, 0.06, p.z + t.x * width * side);
        uv.push(i / n, side / 2 + 0.5);
      }
      if (i < n) index.push(i * 2, i * 2 + 1, i * 2 + 2, i * 2 + 1, i * 2 + 3, i * 2 + 2);
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(position, 3));
    geometry.setAttribute('uv', new THREE.Float32BufferAttribute(uv, 2));
    geometry.setIndex(index);
    const material = new THREE.ShaderMaterial({
      vertexShader: roadVert, fragmentShader: roadFrag, side: THREE.DoubleSide,
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: {
        uTravel: { value: 0 }, uLength: { value: curve.getLength() }, uAmount: { value: 0 }, uFail: { value: 0 },
        uCool: { value: COOL }, uHot: { value: HOT }, uFogFar: { value: FOG_FAR },
      },
    });
    this.content.add(new THREE.Mesh(geometry, material));
    return { material, travel: 0 };
  }

  build(system: System): void {
    this.content.traverse((o) => {
      if (o instanceof THREE.Mesh) {
        o.geometry.dispose();
        (o.material as THREE.Material).dispose();
        if (o instanceof THREE.InstancedMesh) o.dispose();
      }
    });
    this.content.clear();
    this.labels.replaceChildren();
    this.roads = [];
    this.arrivals = [];
    this.system = system;
    const { spots, width } = arrange(system);

    this.buildings = system.services.map((s, i) => {
      const group = new THREE.Group();
      group.position.set(spots[i].x, 0, spots[i].z);
      const tower = this.towerMaterial(i * 7.31 + 2, 1.9, s.role === 'app' ? [0.5, 0.56] : [0.4, 0.62]);
      const shown = Math.min(s.copies, 4);
      const { parts, top } = shape(s.role, s.workers);
      for (let c = 0; c < shown; c++) {
        for (const part of parts) {
          const mesh = new THREE.Mesh(c ? part.clone() : part, tower);
          mesh.position.z = (c - (shown - 1) / 2) * 4;
          mesh.userData.service = i;
          group.add(mesh);
        }
      }
      const beacon = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>(
        new THREE.SphereGeometry(0.22, 12, 8), new THREE.MeshBasicMaterial({ color: HOT.clone().multiplyScalar(3) }));
      beacon.position.y = top + 0.35;
      beacon.visible = false;
      const queue = new THREE.InstancedMesh(
        new THREE.BoxGeometry(1.1, 0.16, 1.1), new THREE.MeshBasicMaterial({ color: HOT.clone().multiplyScalar(0.8) }), QUEUE_PLATES);
      const m = new THREE.Matrix4();
      for (let p = 0; p < QUEUE_PLATES; p++) queue.setMatrixAt(p, m.makeTranslation(-3.6, 0.15 + p * 0.27, 0));
      queue.count = 0;
      queue.frustumCulled = false;
      const halo = new THREE.MeshBasicMaterial({
        map: this.haloTexture(), color: COOL, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, opacity: 0.5,
      });
      const light = new THREE.Mesh(new THREE.PlaneGeometry(13, 9 + shown * 4).rotateX(-Math.PI / 2), halo);
      light.position.y = 0.03;
      group.add(beacon, queue, light);
      this.content.add(group);

      const label = document.createElement('button');
      label.type = 'button';
      label.className = 'label';
      const name = document.createElement('b');
      name.textContent = s.name;
      const state = document.createElement('span');
      label.append(name, state);
      label.addEventListener('click', () => this.onPick(i));
      this.labels.append(label);
      return { group, tower, beacon, queue, halo, top, label, state, size: [96, 42], lit: 0.9, alarm: 0 };
    });

    const at = (i: number, dx: number) => new THREE.Vector3(spots[i].x + dx, 0, spots[i].z);
    system.services.forEach((s, i) => s.edges.forEach((e, n) => {
      const back = spots[e.to].x <= spots[i].x;
      this.roads.push(this.road(at(i, back ? 0 : 1.6), at(e.to, back ? 0 : -1.8), back ? 9 : (n % 2 ? 1 : -1) * 1.6));
    }));
    for (const e of system.entry) {
      for (const z of [-15, 0, 15]) {
        this.arrivals.push(this.road(new THREE.Vector3(-width / 2 - 26, 0, z + spots[e].z), at(e, -1.6), 0));
      }
    }
    this.place();
  }

  private halos?: THREE.Texture;
  private haloTexture(): THREE.Texture {
    if (this.halos) return this.halos;
    const c = document.createElement('canvas');
    c.width = c.height = 128;
    const x = c.getContext('2d')!;
    const g = x.createRadialGradient(64, 64, 0, 64, 64, 64);
    g.addColorStop(0, 'rgba(255,255,255,.55)');
    g.addColorStop(0.5, 'rgba(255,255,255,.13)');
    g.addColorStop(1, 'rgba(255,255,255,0)');
    x.fillStyle = g;
    x.fillRect(0, 0, 128, 128);
    return (this.halos = new THREE.CanvasTexture(c));
  }

  /** Moves the camera away until every service is visible between the panels and under the headline. */
  private place(): void {
    const { clientWidth: w, clientHeight: h } = this.canvas;
    const free = Math.max(0.3, 1 - this.reserved('--covered') / Math.max(1, w));
    const top = this.above = this.reserved('--above'), bottom = this.reserved('--below');
    this.camera.setViewOffset(w, h, 0, (bottom - top) / 2, w, h);
    const direction = new THREE.Vector3(-0.66, 0.5, 0.7).normalize();
    this.controls.target.set(0, 1.5, 0);
    for (let distance = 30; distance <= 94; distance += 2) {
      this.camera.position.copy(direction).multiplyScalar(distance);
      this.camera.lookAt(this.controls.target);
      this.camera.updateMatrixWorld();
      const fits = this.buildings.every((b) => {
        const low = this.point.copy(b.group.position).project(this.camera).x;
        const high = this.point.copy(b.group.position).setY(b.top + 3).project(this.camera);
        return Math.abs(low) < free * 0.86 && Math.abs(high.x) < free * 0.86 && 
          (top ? (0.5 - high.y * 0.5) * h > top + 34 : high.y < 0.5);
      });
      if (fits) break;
    }
    this.controls.update();
  }

  private above = 0;
  /** Pixels that the text and the panels cover, from the style sheet. */
  private reserved(name: string): number {
    return parseFloat(getComputedStyle(this.canvas.parentElement!).getPropertyValue(name)) || 0;
  }

  private resize(move = true): void {
    const { clientWidth: w, clientHeight: h } = this.canvas.parentElement!;
    if (!w || !h) return;
    const ratio = Math.min(devicePixelRatio, w * h > 1_600_000 ? 1.25 : 1.75) * this.quality;
    this.renderer.setPixelRatio(ratio);
    this.renderer.setSize(w, h, false);
    this.composer.setPixelRatio(ratio);
    this.composer.setSize(w, h);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    if (move && this.system && this.controls.autoRotate) this.place();
  }

  private quality = 1;
  private slow = 0;
  /** Draws fewer pixels on a slow graphics card. */
  private adapt(passed: number): void {
    if (document.hidden || passed > 1) return;
    this.slow = Math.max(0, this.slow + (passed > 1 / 28 ? passed : -passed * 0.5));
    if (this.slow < 1.2 || this.quality < 0.45) return;
    this.slow = 0;
    this.quality *= 0.72;
    if (this.quality < 0.6) this.bloom.enabled = false;
    this.resize(false);
  }

  private frame(now: number): void {
    this.timer.update(now);
    const passed = this.timer.getDelta();
    const delta = Math.min(passed, 0.1);
    const time = this.timer.getElapsed();
    const { run, step } = this.onFrame(Math.min(passed, 1));
    this.adapt(passed);
    const ease = 1 - Math.exp(-delta * 7);
    this.controls.update();

    if (run && this.system) {
      const i = Math.min(run.ok.length - 1, Math.floor(step));
      // A second at a time, because single steps jump.
      const recent = Array.from({ length: 4 }, (_, k) => Math.max(0, i - k));
      const sum = (f: (at: number) => number) => recent.reduce((a, at) => a + f(at), 0);
      const ok = sum((at) => run.ok[at]), bad = sum((at) => run.failed[at]);
      const target = ok + bad ? ok / (ok + bad) : i < 4 ? 1 : 0;
      this.served += (target - this.served) * ease * 0.7;

      this.buildings.forEach((b, s) => {
        const [busy, waiting, , up] = run.services[s][i];
        const failed = sum((at) => run.services[s][at][2]);
        const sent = this.incoming(s, run, recent);
        const share = failed ? Math.min(1, failed / Math.max(sent, failed)) : 0;
        b.lit += ((up ? 0.92 - share * 0.75 : 0) - b.lit) * ease;
        b.alarm += ((up ? Math.max(share, busy >= 98 && waiting > 20 ? 0.8 : 0) : 1) - b.alarm) * ease;
        b.tower.uniforms.uTime.value = time;
        b.tower.uniforms.uLit.value = b.lit;
        b.tower.uniforms.uAlarm.value = b.alarm;
        b.beacon.visible = b.alarm > 0.25 && (this.calm.matches || Math.sin(time * 7) > -0.2);
        b.halo.color.copy(COOL).lerp(HOT, b.alarm);
        b.halo.opacity = 0.2 + b.lit * 0.3 + b.alarm * 0.35;
        b.queue.count = waiting ? Math.min(QUEUE_PLATES, Math.ceil(Math.log2(waiting + 1) * 2.2)) : 0;
        const text = !up ? 'down' : waiting > 5 ? `${waiting} waiting` : share > 0.03 ? `${Math.round(share * 100)}% failing` : `${busy}% busy`;
        if (b.state.textContent !== text) {
          b.state.textContent = text;
          b.size = [b.label.offsetWidth, b.label.offsetHeight];
        }
        b.label.classList.toggle('bad', !up || share > 0.03 || waiting > 5);
      });
      this.roads.forEach((r, e) => this.flow(r, sum((at) => run.edges[e][at][0]), sum((at) => run.edges[e][at][1]), delta));
      for (const r of this.arrivals) this.flow(r, (ok + bad) / this.arrivals.length, bad / this.arrivals.length, delta);
    }
    this.homes.uniforms.uTime.value = time;
    this.homes.uniforms.uLit.value = this.served * 0.62;
    this.ground.uniforms.uServed.value = this.served;
    FOG.copy(NIGHT).lerp(WARM, 0.022 * this.served);
    this.sky.uniforms.uServed.value = this.served;
    this.composer.render(delta);
    this.write();
  }

  private incoming(service: number, run: Timeline, recent: number[]): number {
    let e = 0, total = 0;
    this.system!.services.forEach((s) => s.edges.forEach((x) => {
      if (x.to === service) for (const at of recent) total += run.edges[e][at][0];
      e++;
    }));
    if (this.system!.entry.includes(service)) for (const at of recent) total += run.ok[at] + run.failed[at];
    return total;
  }

  private flow(r: Road, sent: number, failed: number, delta: number): void {
    const u = r.material.uniforms;
    r.travel += delta * (this.calm.matches ? 0.5 : 2.4);
    u.uTravel.value = r.travel;
    u.uAmount.value += ((sent ? Math.min(0.95, 0.14 + Math.log10(sent + 1) * 0.24) : 0) - u.uAmount.value) * 0.12;
    u.uFail.value += ((sent ? Math.min(1, failed / sent) : 0) - u.uFail.value) * 0.12;
  }

  private point = new THREE.Vector3();
  private write(): void {
    const { clientWidth: w, clientHeight: h } = this.canvas;
    const placed: { x: number; y: number; w: number; h: number }[] = [];
    const list = this.buildings.map((b) => {
      this.point.copy(b.group.position).setY(b.top + 1.3).project(this.camera);
      const x = (this.point.x * 0.5 + 0.5) * w, y = (0.5 - this.point.y * 0.5) * h;
      return { b, x, y, w: b.size[0], h: b.size[1], shown: this.point.z < 1 };
    });
    // From front to back. A name that would cover another one moves up.
    list.sort((p, q) => q.y - p.y);
    for (const l of list) {
      for (let again = 0; again < placed.length; again++) {
        const hit = placed.find((o) => Math.abs(o.x - l.x) < (o.w + l.w) / 2 && l.y > o.y - o.h - 2 && l.y - l.h < o.y);
        if (!hit) break;
        l.y = hit.y - hit.h - 3;
      }
      if (l.shown) placed.push(l);
    }
    // In a low window there is no room above. Then names move down, under the headline.
    placed.sort((p, q) => p.y - q.y);
    if (this.above) placed.forEach((l, i) => {
      l.y = Math.max(l.y, this.above + l.h);
      for (const o of placed.slice(0, i)) if (Math.abs(o.x - l.x) < (o.w + l.w) / 2 && l.y - l.h < o.y + 3 && l.y > o.y - o.h) l.y = o.y + l.h + 3;
    });
    for (const l of list) {
      l.b.label.style.transform = `translate(${l.x.toFixed(1)}px, ${l.y.toFixed(1)}px) translate(-50%, -100%)`;
      l.b.label.style.visibility = l.shown ? 'visible' : 'hidden';
    }
  }
}
