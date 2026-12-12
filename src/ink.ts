import type { Pen, Rect } from './model'

export type Point = [number, number]
export type Stroke = Pen & { points: Point[] }

export function context(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')
  if (!ctx) throw Error('A 2D canvas is required.')
  return ctx
}

function prepare(ctx: CanvasRenderingContext2D, pen: Pen) {
  ctx.lineWidth = pen.size
  ctx.strokeStyle = ctx.fillStyle = pen.color
  ctx.lineJoin = ctx.lineCap = 'round'
  ctx.beginPath()
}

function mid([x, y]: Point, [a, b]: Point): Point {
  return [(x + a) / 2, (y + b) / 2]
}

// A single segment routine paints both live ink and undo replay.
function render(ctx: CanvasRenderingContext2D, path: Stroke, start: number, end: boolean) {
  const { points: p } = path
  if (!p.length) return
  prepare(ctx, path)
  if (!start) {
    ctx.arc(...p[0]!, path.size / 2, 0, 2 * Math.PI)
    ctx.fill()
    ctx.beginPath()
  }
  const i = Math.max(start, 1)
  ctx.moveTo(...(i === 1 ? p[0]! : mid(p[i - 2]!, p[i - 1]!)))
  for (let k = i; k < p.length; k++) {
    ctx.quadraticCurveTo(...p[k - 1]!, ...mid(p[k - 1]!, p[k]!))
  }
  if (end) ctx.lineTo(...p[p.length - 1]!)
  ctx.stroke()
}

export class Paper {
  readonly ctx: CanvasRenderingContext2D
  readonly strokes: Stroke[] = []
  private active: { pointer: number; path: Stroke; rendered: number; zeroMask: boolean; rect: DOMRect } | null = null
  private frame = 0
  private recoverDrag = false
  private sx = 1
  private sy = 1
  enabled = true
  mac = false

  constructor(readonly canvas: HTMLCanvasElement, private pen: () => Pen,
              private changed: () => void, private begin?: () => void) {
    this.ctx = context(canvas)
    canvas.addEventListener('contextmenu', e => e.preventDefault())
    const start = (e: PointerEvent) => {
      e.preventDefault()
      this.begin?.()
      try { canvas.setPointerCapture(e.pointerId) }
      catch {
        // An already-held pointer may not belong to this webview. In that
        // case the first button-up or canvas exit seals the visible portion.
      }
      const pen = this.pen()
      const path = { color: pen.color, size: pen.size, points: [] }
      this.strokes.push(path)
      // Some Mac input sources report buttons=0 even on pointerdown.
      // Trust only an explicit down with capture for that kind of drag.
      const zeroMask = this.mac && e.type === 'pointerdown' && e.buttons === 0 && canvas.hasPointerCapture(e.pointerId)
      // The pad stays fixed during a drag. Avoid a layout read per coalesced sample.
      this.active = { pointer: e.pointerId, path, rendered: 0, zeroMask, rect: canvas.getBoundingClientRect() }
      for (const point of e.getCoalescedEvents?.() ?? []) this.add(point)
      this.add(e)
      this.flush(false)
    }
    // A press on the toolbar must never start a stroke as it moves off the control.
    document.addEventListener('pointerdown', () => { this.recoverDrag = false }, true)
    canvas.addEventListener('pointerdown', e => {
      // macOS can translate Control + primary click to a secondary click.
      if (!this.enabled || !e.isPrimary || this.active ||
          (e.button !== 0 && !(this.mac && e.ctrlKey && e.button === 2))) return
      start(e)
    })
    canvas.addEventListener('pointermove', e => {
      // The press can precede the first visible frame by a few milliseconds.
      // Recover at the first observed point. Never invent a connecting line.
      if (this.recoverDrag && this.enabled && e.isPrimary) {
        this.recoverDrag = false
        if (!this.active && (e.buttons === 1 || (this.mac && e.ctrlKey && e.buttons === 2))) {
          start(e)
          return
        }
      }
      if (this.active?.pointer !== e.pointerId) return
      if (e.buttons !== 0) this.active.zeroMask = false
      else if (!this.active.zeroMask || !canvas.hasPointerCapture(e.pointerId)) {
        this.seal()
        return
      }
      for (const point of e.getCoalescedEvents?.() ?? []) this.add(point)
      this.add(e)
      if (!this.frame) this.frame = requestAnimationFrame(() => this.flush(false))
    })
    canvas.addEventListener('pointerleave', e => {
      if (this.active?.pointer === e.pointerId && !canvas.hasPointerCapture(e.pointerId)) this.seal()
    })
    canvas.addEventListener('pointerup', e => {
      if (this.active?.pointer !== e.pointerId) return
      this.add(e)
      this.seal()
    })
    for (const name of ['pointercancel', 'lostpointercapture'] as const) {
      canvas.addEventListener(name, e => {
        if (this.active?.pointer === e.pointerId) this.seal()
      })
    }
  }

  arm() {
    this.enabled = this.recoverDrag = true
  }

  resize(width: number, height: number) {
    this.canvas.width = width
    this.canvas.height = height
    const box = this.canvas.getBoundingClientRect()
    if (this.active) this.active.rect = box
    this.sx = width / (box.width || width || 1)
    this.sy = height / (box.height || height || 1)
    this.ctx.setTransform(this.sx, 0, 0, this.sy, 0, 0)
    this.repaint()
  }

  private add(e: PointerEvent) {
    const { path: { points }, rect } = this.active!
    const x = Math.max(0, Math.min(rect.width, e.clientX - rect.left))
    const y = Math.max(0, Math.min(rect.height, e.clientY - rect.top))
    const prev = points.at(-1)
    if (!prev || Math.hypot(x - prev[0], y - prev[1]) > 0.3) points.push([x, y])
  }

  private flush(end: boolean) {
    cancelAnimationFrame(this.frame)
    this.frame = 0
    if (!this.active) return
    render(this.ctx, this.active.path, this.active.rendered, end)
    this.active.rendered = this.active.path.points.length
    this.changed()
  }

  seal() {
    if (!this.active) return
    const id = this.active.pointer
    this.flush(true)
    this.active = null
    if (this.canvas.hasPointerCapture(id)) this.canvas.releasePointerCapture(id)
  }

  private repaint() {
    this.ctx.clearRect(0, 0, this.canvas.width / this.sx, this.canvas.height / this.sy)
    for (const path of this.strokes) render(this.ctx, path, 0, true)
    this.changed()
  }

  undo() {
    this.seal()
    this.strokes.pop()
    this.repaint()
  }

  clear() {
    this.seal()
    this.strokes.length = 0
    this.repaint()
  }

  get scale(): Point { return [this.sx, this.sy] }
}

// True when a sampled line crosses the rectangle, even if both ends miss it.
function hits([x, y]: Point, [u, v]: Point, rect: Rect, margin: number) {
  let start = 0, end = 1
  for (let axis = 0; axis < 2; axis++) {
    const pos = axis ? y : x
    const delta = (axis ? v : u) - pos
    const low = rect[axis]! - margin - pos
    const high = rect[axis + 2]! + margin - pos
    if (!delta) {
      if (low > 0 || high < 0) return false
    } else {
      start = Math.max(start, (delta > 0 ? low : high) / delta)
      end = Math.min(end, (delta > 0 ? high : low) / delta)
      if (start > end) return false
    }
  }
  return true
}

type Extent = { ink: Rect; context: Rect; count: number; last: Point }

// Cache the extent per stroke. A long drag only has to inspect new samples.
export class Crop {
  private cache = new WeakMap<Stroke, Extent>()
  constructor(private width: number, private height: number, private scale: Point,
              private objects: Rect[]) {}

  bounds(strokes: Stroke[], blank: boolean): Rect | null {
    const [sx, sy] = this.scale
    let l = this.width, t = this.height, r = 0, b = 0
    for (const stroke of strokes) {
      const px = (stroke.size / 2 + 1) * sx, py = (stroke.size / 2 + 1) * sy
      let extent = this.cache.get(stroke)
      if (!extent) {
        extent = { ink: [this.width, this.height, 0, 0], context: [this.width, this.height, 0, 0],
                   count: 0, last: [0, 0] }
        this.cache.set(stroke, extent)
      }
      const { ink, context: obj } = extent
      for (let i = extent.count; i < stroke.points.length; i++) {
        const point = stroke.points[i]!
        const x = point[0] * sx, y = point[1] * sy
        ink[0] = Math.min(ink[0], x - px)
        ink[1] = Math.min(ink[1], y - py)
        ink[2] = Math.max(ink[2], x + px)
        ink[3] = Math.max(ink[3], y + py)
        const next: Point = [x, y]
        for (const rect of this.objects) {
          if (!hits(i ? extent.last : next, next, rect, 12 * sx + px)) continue
          obj[0] = Math.min(obj[0], rect[0])
          obj[1] = Math.min(obj[1], rect[1])
          obj[2] = Math.max(obj[2], rect[2])
          obj[3] = Math.max(obj[3], rect[3])
        }
        extent.last = next
      }
      extent.count = stroke.points.length
      const a = blank ? ink : obj
      l = Math.min(l, ink[0], a[0])
      t = Math.min(t, ink[1], a[1])
      r = Math.max(r, ink[2], a[2])
      b = Math.max(b, ink[3], a[3])
    }
    if (l >= r || t >= b) return null
    return [Math.max(0, Math.floor(l - 23 * sx)), Math.max(0, Math.floor(t - 23 * sy)),
            Math.min(this.width, Math.ceil(r + 23 * sx)), Math.min(this.height, Math.ceil(b + 23 * sy))]
  }
}
