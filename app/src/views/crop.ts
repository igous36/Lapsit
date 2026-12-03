// 画布区域框选：在这个软件最近一次窗口录制的画面上拖一个框，以后只录框里的部分（不录工具栏和面板）。
// 存的是相对窗口的 0–1 坐标，窗口大小变了也能用。

import { api, fileSrc, type Binding, type RelRect } from '../api';
import { button, el } from '../dom';
import { customDialog } from '../overlay';

export async function pickCrop(binding: Binding): Promise<RelRect | null | undefined> {
  const preview = binding.crop ? null : await api.bindingPreview(binding.process).catch(() => null);
  return new Promise((resolve) => {
    const cancel = button('取消', 'secondary');
    const whole = button('录制整个窗口', 'secondary');
    const save = button('保存区域', 'primary');
    let rect: RelRect | null = binding.crop;
    const body: (Node | string)[] = [];

    if (binding.crop) {
      // 已经设过区域：存下来的窗口帧是裁剪过的，不能在上面重新框选
      save.hidden = true;
      body.push(
        el('p', {}, [
          `当前只录窗口里的一块区域（左 ${pct(binding.crop.x)}、上 ${pct(binding.crop.y)}、宽 ${pct(binding.crop.width)}、高 ${pct(binding.crop.height)}）。`,
        ]),
        el('p', { class: 'muted' }, ['要重新框选，先改成录制整个窗口，用窗口录制录几帧后再来框选。']),
      );
    } else if (!preview) {
      save.hidden = true;
      whole.hidden = true;
      body.push(
        el('p', {}, [`还没有 ${binding.name} 的窗口录制画面。`]),
        el('p', { class: 'muted' }, ['打开这个软件画几笔（录制服务会用窗口录制），再回来在画面上框出画布区域。用 Photoshop 插件录制时不需要框选。']),
      );
    } else {
      const img = el('img', { class: 'crop__img', src: fileSrc(preview.path), alt: '', draggable: 'false' });
      const box = el('div', { class: 'crop__box', hidden: true });
      const stage = el('div', { class: 'crop__stage' }, [img, box]);
      const hint = el('p', { class: 'muted' }, [`底图：${preview.artwork} 的最近一帧（${preview.width}×${preview.height}）。在画面上拖出画布所在的区域。`]);
      body.push(hint, stage);
      save.disabled = true;
      let start: { x: number; y: number } | null = null;
      const toRel = (e: PointerEvent) => {
        const r = img.getBoundingClientRect();
        return { x: clamp((e.clientX - r.left) / r.width), y: clamp((e.clientY - r.top) / r.height) };
      };
      const draw = () => {
        if (!rect) return;
        box.hidden = false;
        box.style.left = `${rect.x * 100}%`;
        box.style.top = `${rect.y * 100}%`;
        box.style.width = `${rect.width * 100}%`;
        box.style.height = `${rect.height * 100}%`;
      };
      stage.addEventListener('pointerdown', (e) => {
        start = toRel(e);
        stage.setPointerCapture(e.pointerId);
      });
      stage.addEventListener('pointermove', (e) => {
        if (!start) return;
        const p = toRel(e);
        rect = { x: Math.min(start.x, p.x), y: Math.min(start.y, p.y), width: Math.abs(p.x - start.x), height: Math.abs(p.y - start.y) };
        draw();
      });
      stage.addEventListener('pointerup', () => {
        start = null;
        save.disabled = !rect || rect.width < 0.05 || rect.height < 0.05;
      });
    }

    const d = customDialog(`画布区域 · ${binding.name}`, body, [whole, cancel, save]);
    cancel.addEventListener('click', () => {
      d.close();
      resolve(undefined);
    });
    whole.addEventListener('click', () => {
      d.close();
      resolve(null);
    });
    save.addEventListener('click', () => {
      d.close();
      resolve(rect);
    });
  });
}

const clamp = (v: number) => Math.min(1, Math.max(0, v));
const pct = (v: number) => `${Math.round(v * 100)}%`;
