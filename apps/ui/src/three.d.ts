// What the 3D graph uses of three.js, declared here because the package carries no types of its own and the
// window takes no package for them (S294). Only what Graph3D.tsx and stageScene.ts call is named.

declare module "three" {
  export class Vector2 {
    constructor(x?: number, y?: number);
    x: number;
    y: number;
    set(x: number, y: number): this;
  }
  export class Vector3 {
    constructor(x?: number, y?: number, z?: number);
    x: number;
    y: number;
    z: number;
    set(x: number, y: number, z: number): this;
    setScalar(s: number): this;
    copy(v: { x: number; y: number; z: number }): this;
    clone(): Vector3;
    add(v: Vector3): this;
    sub(v: Vector3): this;
    multiplyScalar(s: number): this;
    normalize(): this;
    length(): number;
    distanceTo(v: Vector3): number;
    /** From the scene's own space to the camera's picture: -1 to 1 across and down it. */
    project(camera: Camera): this;
  }
  export class Color {
    constructor(colour?: string | number);
    set(colour: string): this;
    getHexString(): string;
  }
  export class Layers {
    set(layer: number): void;
    enable(layer: number): void;
    disable(layer: number): void;
  }
  export class Object3D {
    position: Vector3;
    scale: Vector3;
    /** Which way is up for it: a camera's says how its picture is turned. */
    up: Vector3;
    visible: boolean;
    layers: Layers;
    renderOrder: number;
    children: Object3D[];
    parent: Object3D | null;
    /** Where it is and how it is turned in the scene: its first three columns are its right, up and back. */
    matrixWorld: { elements: number[] };
    add(...objects: Object3D[]): this;
    remove(...objects: Object3D[]): this;
    updateMatrixWorld(force?: boolean): void;
  }
  export class Group extends Object3D {}
  export class Scene extends Object3D {
    /** The colour the scene clears its picture to, in whatever space the picture is being drawn in. */
    background: Color | null;
    /** Called by the renderer before it draws the scene. */
    onBeforeRender: () => void;
  }
  export class Camera extends Object3D {
    /** The angle the picture takes in, top to bottom, in degrees: a perspective camera has one. */
    fov?: number;
  }
  export class PerspectiveCamera extends Camera {
    constructor(fov?: number, aspect?: number);
  }
  export class Light extends Object3D {
    intensity: number;
    /** A light that falls from one side, where an ambient one falls from everywhere. */
    isDirectionalLight?: boolean;
  }
  export class Material {
    opacity: number;
    transparent: boolean;
    depthWrite: boolean;
    depthTest: boolean;
    needsUpdate: boolean;
    dispose(): void;
  }
  type Surface = { color?: string; transparent?: boolean; opacity?: number; side?: number; depthWrite?: boolean };
  export class MeshLambertMaterial extends Material {
    constructor(surface?: Surface & { emissive?: string; emissiveIntensity?: number });
    color: Color;
    emissive: Color;
    emissiveIntensity: number;
  }
  export class MeshBasicMaterial extends Material {
    constructor(surface?: Surface);
    color: Color;
  }
  export class SpriteMaterial extends Material {
    map: { dispose(): void } | null;
  }
  export class BufferGeometry {
    dispose(): void;
  }
  export class SphereGeometry extends BufferGeometry {
    constructor(radius?: number, across?: number, down?: number);
  }
  export class Mesh extends Object3D {
    constructor(geometry?: BufferGeometry, material?: Material);
    geometry: BufferGeometry;
    material: Material;
  }
  export class Sprite extends Object3D {
    material: SpriteMaterial;
    /** The point of the sprite that sits at its position: (0.5, 1) is the middle of its top edge. */
    center: Vector2;
  }
  export class WebGLRenderTarget {
    samples: number;
    dispose(): void;
  }
  export class WebGLRenderer {
    autoClear: boolean;
    setRenderTarget(target: WebGLRenderTarget | null): void;
    render(scene: Scene, camera: Camera): void;
  }
  export const BackSide: number;
}

declare module "three/addons/postprocessing/Pass.js" {
  import type { WebGLRenderer, WebGLRenderTarget } from "three";
  export class Pass {
    enabled: boolean;
    needsSwap: boolean;
    clear: boolean;
    renderToScreen: boolean;
    setSize(width: number, height: number): void;
    render(renderer: WebGLRenderer, writeBuffer: WebGLRenderTarget, readBuffer: WebGLRenderTarget): void;
    dispose(): void;
  }
}

declare module "three/addons/postprocessing/UnrealBloomPass.js" {
  import type { Vector2 } from "three";
  import { Pass } from "three/addons/postprocessing/Pass.js";
  export class UnrealBloomPass extends Pass {
    constructor(resolution: Vector2, strength: number, radius: number, threshold: number);
    strength: number;
    radius: number;
    threshold: number;
  }
}

declare module "three/addons/postprocessing/OutputPass.js" {
  import { Pass } from "three/addons/postprocessing/Pass.js";
  export class OutputPass extends Pass {}
}
