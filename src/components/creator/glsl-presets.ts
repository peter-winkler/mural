import { type BlendMode, type PropertyDef } from "@/types/tauri";

export interface LayerPresetOptions {
  glsl: string;
  blendMode: BlendMode;
  opacity: number;
  properties?: Record<string, PropertyDef>;
}

export interface GlslPreset {
  label: string;
  description: string;
  category: "Overlay" | "Distortion" | "Particles";
  blendMode: BlendMode;
  opacity: number;
  glsl: string;
  properties?: Record<string, PropertyDef>;
}

export const GLSL_PRESETS: GlslPreset[] = [
  // ── Overlays ──────────────────────────────────────────────────────────────
  {
    label: "Vignette",
    description: "Darken edges",
    category: "Overlay",
    blendMode: "normal",
    opacity: 0.85,
    glsl: `precision mediump float;
uniform vec2 iResolution;
void main() {
  vec2 uv = gl_FragCoord.xy / iResolution.xy;
  vec2 p = uv * 2.0 - 1.0;
  p.x *= iResolution.x / iResolution.y;
  float d = length(p);
  float v = smoothstep(0.4, 1.5, d);
  gl_FragColor = vec4(0.0, 0.0, 0.0, v);
}`,
  },
  {
    label: "Film Grain",
    description: "Animated noise",
    category: "Overlay",
    blendMode: "screen",
    opacity: 0.15,
    glsl: `precision mediump float;
uniform vec2 iResolution;
uniform float iTime;
float hash21(vec2 p) {
  p = fract(p * vec2(234.34, 435.345));
  p += dot(p, p + 34.23);
  return fract(p.x * p.y);
}
void main() {
  vec2 uv = gl_FragCoord.xy / iResolution.xy;
  float grain = hash21(uv + fract(iTime * 30.0));
  gl_FragColor = vec4(vec3(grain), 1.0);
}`,
  },
  {
    label: "CRT Scanlines",
    description: "Alternating dark lines",
    category: "Overlay",
    blendMode: "multiply",
    opacity: 0.7,
    glsl: `precision mediump float;
void main() {
  float line = mod(floor(gl_FragCoord.y), 2.0);
  float v = mix(0.75, 1.0, line);
  gl_FragColor = vec4(vec3(v), 1.0);
}`,
  },
  {
    label: "Color Wash",
    description: "Animated color tint",
    category: "Overlay",
    blendMode: "screen",
    opacity: 0.2,
    glsl: `precision mediump float;
uniform float iTime;
void main() {
  vec3 a = vec3(0.05, 0.1, 0.3);
  vec3 b = vec3(0.3, 0.05, 0.1);
  float t = sin(iTime * 0.5) * 0.5 + 0.5;
  gl_FragColor = vec4(mix(a, b, t), 1.0);
}`,
  },
  {
    label: "God Rays",
    description: "Radial light from above",
    category: "Overlay",
    blendMode: "screen",
    opacity: 0.3,
    glsl: `void main() {
  vec2 uv = vUv - vec2(0.5, 0.42);
  float a = atan(uv.y, uv.x);
  float d = length(uv);
  float rays = pow(max(0.0, 0.5 + 0.5 * sin(a * 8.0 + iTime)), 4.0);
  float fade = (1.0 - smoothstep(0.0, 0.75, d)) * rays;
  gl_FragColor = vec4(vec3(fade), 1.0);
}`,
  },
  // ── Distortion (reads iChannel0) ──────────────────────────────────────────
  {
    label: "Water Ripple",
    description: "UV wave warp → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `void main() {
  vec2 uv = vUv;
  float w = 0.018 * sin(uv.y * 12.0 + iTime * 2.5)
          + 0.008 * sin(uv.x * 7.0 - iTime * 1.8);
  gl_FragColor = texture2D(iChannel0, uv + vec2(w));
}`,
  },
  {
    label: "Heat Haze",
    description: "Rising heat shimmer → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `void main() {
  vec2 uv = vUv;
  float heat = 1.0 - uv.y;
  float d = 0.012 * heat * sin(uv.x * 15.0 + iTime * 3.0)
          + 0.006 * heat * sin(uv.x * 30.0 - iTime * 5.0);
  gl_FragColor = texture2D(iChannel0, vec2(uv.x, uv.y + d));
}`,
  },
  {
    label: "Chromatic Aberration",
    description: "RGB channel split → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `void main() {
  float off = 0.008 + 0.004 * sin(iTime * 0.7);
  float r = texture2D(iChannel0, vUv + vec2(off, 0.0)).r;
  float g = texture2D(iChannel0, vUv).g;
  float b = texture2D(iChannel0, vUv - vec2(off, 0.0)).b;
  gl_FragColor = vec4(r, g, b, 1.0);
}`,
  },
  {
    label: "Glitch",
    description: "Horizontal slice offset → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 0.8,
    glsl: `float ghash(float n) { return fract(sin(n) * 43758.5453); }
void main() {
  float t = floor(iTime * 8.0);
  float band = floor(vUv.y * 16.0) / 16.0;
  float r = ghash(band + t);
  float off = r > 0.85 ? (ghash(band * 3.7 + t) - 0.5) * 0.12 : 0.0;
  gl_FragColor = texture2D(iChannel0, vec2(fract(vUv.x + off), vUv.y));
}`,
  },
  {
    label: "Shake",
    description: "Random camera jitter → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `float jhash(float n) { return fract(sin(n) * 43758.5453); }
void main() {
  float t = floor(iTime * 20.0);
  vec2 j = (vec2(jhash(t), jhash(t + 1.7)) - 0.5) * 0.02;
  gl_FragColor = texture2D(iChannel0, vUv + j);
}`,
  },
  {
    label: "Scroll",
    description: "Continuous vertical scroll → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `void main() {
  vec2 uv = vec2(vUv.x, fract(vUv.y + iTime * 0.06));
  gl_FragColor = texture2D(iChannel0, uv);
}`,
  },
  {
    label: "Pulse",
    description: "Rhythmic zoom scale → iChannel0",
    category: "Distortion",
    blendMode: "normal",
    opacity: 1.0,
    glsl: `void main() {
  float scale = 1.0 + 0.04 * sin(iTime * 2.5);
  vec2 uv = (vUv - 0.5) * scale + 0.5;
  gl_FragColor = texture2D(iChannel0, uv);
}`,
  },
  {
    label: "Bloom",
    description: "Blurred bright areas → iChannel0",
    category: "Distortion",
    blendMode: "add",
    opacity: 0.3,
    glsl: `void main() {
  vec3 col = vec3(0.0);
  for(int x = -2; x <= 2; x++) {
    for(int y = -2; y <= 2; y++) {
      vec2 off = vec2(float(x), float(y)) * 3.0 / iResolution;
      col += texture2D(iChannel0, vUv + off).rgb;
    }
  }
  col /= 25.0;
  float lum = dot(col, vec3(0.299, 0.587, 0.114));
  gl_FragColor = vec4(col * max(0.0, lum - 0.5) * 4.0, 1.0);
}`,
  },
  // ── Particles ────────────────────────────────────────────────────────────
  {
    label: "Rain",
    description: "Falling streaks with wind",
    category: "Particles",
    blendMode: "screen",
    opacity: 0.8,
    properties: {
      uCount: { type: "slider", label: "Particle Count", default: 150, min: 20, max: 500, step: 10 },
      uSpeed: { type: "slider", label: "Speed",          default: 1.0, min: 0.2, max: 3.0, step: 0.1 },
      uWind:  { type: "slider", label: "Wind",           default: 0.0, min: -1.0, max: 1.0, step: 0.05 },
      uColor: { type: "color",  label: "Color",          default: "#aaccee" },
    },
    glsl: `float rhash(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<500;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float ox=rhash(fi*1.37);
    float phase=rhash(fi*2.71);
    float spd=uSpeed*(0.8+0.4*rhash(fi*0.91));
    float t=mod(iTime*spd*0.15+phase,1.0);
    float px=fract(ox+uWind*t*0.1);
    float py=1.0-t;
    float dx=(vUv.x-px)*asp;
    float dy=vUv.y-py;
    float len=0.04*spd;
    if(abs(dx)<0.0012&&dy>-len&&dy<0.0)
      result+=smoothstep(len,0.0,-dy)*0.7;
  }
  result=clamp(result,0.0,1.0);
  gl_FragColor=vec4(uColor*result,result);
}`,
  },
  {
    label: "Snow",
    description: "Drifting flakes with sway",
    category: "Particles",
    blendMode: "screen",
    opacity: 0.9,
    properties: {
      uCount: { type: "slider", label: "Particle Count", default: 80,  min: 10, max: 300, step: 10 },
      uSpeed: { type: "slider", label: "Speed",          default: 0.5, min: 0.1, max: 2.0, step: 0.05 },
      uSize:  { type: "slider", label: "Size",           default: 2.0, min: 0.5, max: 6.0, step: 0.25 },
      uWind:  { type: "slider", label: "Wind",           default: 0.0, min: -0.5, max: 0.5, step: 0.05 },
    },
    glsl: `float shash(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<300;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float ox=shash(fi*1.17);
    float phase=shash(fi*3.31);
    float spd=uSpeed*(0.7+0.6*shash(fi*0.83));
    float t=mod(iTime*spd*0.08+phase,1.0);
    float sway=sin(iTime*shash(fi*0.5+1.3)*1.5+fi)*0.015;
    float px=fract(ox+uWind*t*0.08+sway);
    float py=1.0-t;
    float dx=(vUv.x-px)*asp;
    float dy=vUv.y-py;
    float r=uSize*0.005*(0.7+0.3*shash(fi*0.27));
    result+=smoothstep(r,0.0,length(vec2(dx,dy)))*0.9;
  }
  gl_FragColor=vec4(1.0,1.0,1.0,clamp(result,0.0,1.0));
}`,
  },
  {
    label: "Fire / Embers",
    description: "Rising glowing particles",
    category: "Particles",
    blendMode: "add",
    opacity: 0.7,
    properties: {
      uCount: { type: "slider", label: "Ember Count", default: 60,  min: 10, max: 200, step: 5 },
      uSpeed: { type: "slider", label: "Speed",       default: 1.5, min: 0.3, max: 4.0, step: 0.1 },
      uSize:  { type: "slider", label: "Size",        default: 2.5, min: 0.5, max: 8.0, step: 0.25 },
      uColor: { type: "color",  label: "Color",       default: "#ff6620" },
    },
    glsl: `float fhash(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<200;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float ox=fhash(fi*1.71);
    float phase=fhash(fi*2.39);
    float spd=uSpeed*(0.6+0.8*fhash(fi*0.47));
    float t=mod(iTime*spd*0.12+phase,1.0);
    float drift=sin(iTime*1.2+fi*0.7)*0.03*t;
    float px=fract(0.3+ox*0.4+drift);
    float py=t;
    float r=uSize*0.005*(1.0-t*0.7);
    float fade=(1.0-t)*(1.0-t);
    result+=smoothstep(r,0.0,length(vec2((vUv.x-px)*asp,vUv.y-py)))*fade;
  }
  result=clamp(result,0.0,1.0);
  gl_FragColor=vec4(uColor*result,result);
}`,
  },
  {
    label: "Leaves",
    description: "Falling leaves with drift",
    category: "Particles",
    blendMode: "screen",
    opacity: 0.85,
    properties: {
      uCount: { type: "slider", label: "Leaf Count", default: 20,  min: 3,  max: 80,  step: 1 },
      uSpeed: { type: "slider", label: "Speed",      default: 0.7, min: 0.1, max: 2.0, step: 0.1 },
      uWind:  { type: "slider", label: "Wind",       default: 0.3, min: -1.0, max: 1.0, step: 0.05 },
      uSize:  { type: "slider", label: "Size",       default: 5.0, min: 1.0, max: 12.0, step: 0.5 },
    },
    glsl: `float lhash(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<80;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float ox=lhash(fi*1.23);
    float phase=lhash(fi*2.87);
    float spd=uSpeed*(0.6+0.8*lhash(fi*0.51));
    float t=mod(iTime*spd*0.07+phase,1.0);
    float swing=sin(iTime*lhash(fi*0.9+0.3)*2.0+fi)*0.04;
    float px=fract(ox+uWind*t*0.12+swing);
    float py=1.0-t;
    float angle=iTime*lhash(fi*0.7)*2.0;
    float cs=cos(angle),sn=sin(angle);
    float dx=(vUv.x-px)*asp;
    float dy=vUv.y-py;
    float rx=cs*dx+sn*dy;
    float ry=-sn*dx+cs*dy;
    float r=uSize*0.005;
    result+=smoothstep(r,0.0,max(abs(rx),abs(ry)*0.5))*0.9;
  }
  float v=clamp(result,0.0,1.0);
  gl_FragColor=vec4(vec3(0.18,0.55,0.14)*v,v);
}`,
  },
  {
    label: "Sparkles",
    description: "Twinkling random stars",
    category: "Particles",
    blendMode: "add",
    opacity: 0.6,
    properties: {
      uCount: { type: "slider", label: "Count",         default: 120, min: 10, max: 500, step: 10 },
      uSpeed: { type: "slider", label: "Twinkle Speed", default: 2.0, min: 0.2, max: 6.0, step: 0.2 },
      uSize:  { type: "slider", label: "Size",          default: 1.5, min: 0.3, max: 5.0, step: 0.1 },
      uColor: { type: "color",  label: "Color",         default: "#ffffcc" },
    },
    glsl: `float spark(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<500;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float px=spark(fi*1.11);
    float py=spark(fi*2.37);
    float phase=spark(fi*3.71);
    float b=0.5+0.5*sin(iTime*uSpeed*(0.7+0.6*spark(fi*0.83))+phase*6.28);
    b=b*b;
    float dx=(vUv.x-px)*asp;
    float dy=vUv.y-py;
    result+=smoothstep(uSize*0.004,0.0,length(vec2(dx,dy)))*b;
  }
  result=clamp(result,0.0,1.0);
  gl_FragColor=vec4(uColor*result,result);
}`,
  },
  {
    label: "Bubbles",
    description: "Rising translucent rings",
    category: "Particles",
    blendMode: "screen",
    opacity: 0.7,
    properties: {
      uCount: { type: "slider", label: "Count", default: 30,  min: 5,  max: 100, step: 5 },
      uSpeed: { type: "slider", label: "Speed", default: 0.6, min: 0.1, max: 2.5, step: 0.1 },
      uSize:  { type: "slider", label: "Size",  default: 7.0, min: 2.0, max: 20.0, step: 0.5 },
      uColor: { type: "color",  label: "Color", default: "#88ccff" },
    },
    glsl: `float bhash(float n){return fract(sin(n)*43758.5453);}
void main(){
  float asp=iResolution.x/iResolution.y;
  float result=0.0;
  for(int i=0;i<100;i++){
    if(float(i)>=uCount)break;
    float fi=float(i);
    float ox=bhash(fi*1.47);
    float phase=bhash(fi*3.13);
    float spd=uSpeed*(0.7+0.6*bhash(fi*0.79));
    float t=mod(iTime*spd*0.08+phase,1.0);
    float sway=sin(iTime*0.7+fi*1.3)*0.025;
    float px=fract(ox+sway);
    float py=t;
    float r=uSize*0.005;
    float dx=(vUv.x-px)*asp;
    float dy=vUv.y-py;
    float d=length(vec2(dx,dy));
    float ring=smoothstep(r+0.002,r,d)*(1.0-smoothstep(r*0.7,r*0.85,d));
    float fade=sin(t*3.14159)*(1.0-t*0.5);
    result+=ring*fade*1.5;
  }
  float v=clamp(result,0.0,1.0);
  gl_FragColor=vec4(uColor*v,v);
}`,
  },
];
