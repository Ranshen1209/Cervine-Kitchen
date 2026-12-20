import { BYTE_UNITS, computeByteCalc } from '../core/byteCalc';
import { formatBytes } from '../core/format';
import type { ByteCalcResponse, ByteUnit, FstabMode, MpkEntry } from '../core/types';
import {
  badge,
  button,
  cardHead,
  field,
  kvCell,
  pathControl,
  segmented,
  selectControl,
  setInputValue,
  switchRow,
  tableShell,
  textArea,
  textInput,
  withBusy,
} from '../ui/controls';
import { confirmDialog } from '../ui/dialog';
import { copyText, h, setChildren } from '../ui/dom';
import { icon, type IconName } from '../ui/icons';
import type { View, ViewContext } from './context';

const ACTIVE_KEY = 'cervine.kitchen.tools.active';

type ToolId = 'inspect' | 'byte-calc' | 'merge-sparse' | 'trim-raw' | 'fstab-edit' | 'selinux' | 'mpk-inspect';

interface ToolDef {
  id: ToolId;
  icon: IconName;
  title: string;
  short: string;
  sub: string;
  body: (HTMLElement | null)[];
  foot?: { hint: string; action: HTMLElement };
}

function placeholder(iconName: IconName, title: string, sub: string): HTMLElement {
  return h(
    'div',
    { class: 'ck-tool-placeholder' },
    h('span', { class: 'ck-tool-placeholder-icon' }, icon(iconName, { size: 20 })),
    h('p', { class: 'ck-tool-placeholder-title', text: title }),
    h('p', { class: 'ck-tool-placeholder-sub', text: sub }),
  );
}

function codeBlock(text: string | null, label: string, onCopy: (text: string) => void): HTMLElement {
  return h(
    'div',
    { class: 'ck-code-wrap' },
    h(
      'div',
      { class: 'ck-code-head' },
      h('span', { class: 'cv-field-label', text: label }),
      button({ icon: 'copy', size: 'sm', variant: 'ghost', title: `复制${label}`, disabled: text === null, onClick: () => onCopy(text ?? '') }),
    ),
    h('pre', { class: ['cv-code', text === null && 'is-pending'], text: text === null ? '等待转换' : text || '（空）' }),
  );
}

export function createToolsView(ctx: ViewContext): View {
  const { app } = ctx;
  const copy = (text: string): void => {
    void copyText(text).then((ok) => app.toast(ok ? '已复制到剪贴板' : '复制失败', ok ? 'success' : 'warning'));
  };
  const pickFile = (title: string, extensions?: string[]) => () =>
    app.pickOne({ kind: 'file', title, filters: extensions ? [{ name: title, extensions }, { name: '全部文件', extensions: ['*'] }] : undefined });
  const online = (): boolean => {
    if (app.store.get().backend === 'online') return true;
    app.toast('后端未连接，无法执行该工具', 'warning');
    return false;
  };
  const jobHint = '任务进度与输出将在底部运行日志中实时显示';

  /* 1. inspect-file */
  const inspectPath = pathControl({ ariaLabel: '待探测文件路径', placeholder: '选择镜像、固件包或任意二进制文件', pick: pickFile('选择待探测的文件') });
  const inspectEmpty = placeholder('inspect', '尚未探测文件', '选择文件后点击探测，格式、大小、校验值与头部元数据将显示在这里');
  const inspectResult = h('div', { class: 'ck-tool-result' }, inspectEmpty);
  const inspectBtn = button({
    icon: 'inspect',
    label: '探测',
    variant: 'primary',
    onClick: () =>
      void withBusy(inspectBtn, async () => {
        const path = inspectPath.get();
        if (!path) return app.toast('请先选择文件', 'warning');
        if (!online()) return;
        try {
          const res = await app.api.inspectFile(path);
          const details = tableShell({ caption: '文件元数据', columns: [{ label: '字段' }, { label: '值' }], maxHeight: '420px' });
          details.tbody.replaceChildren(
            ...res.details.map((d) => h('tr', null, h('th', { attrs: { scope: 'row' }, text: d.key }), h('td', { class: 'cv-mono col-wrap', text: d.value }))),
          );
          setChildren(
            inspectResult,
            h(
              'div',
              { class: 'cv-kv-grid' },
              kvCell('文件名', res.fileName, { mono: true }),
              kvCell('格式', res.format, { mono: true }),
              kvCell('大小', `${formatBytes(res.sizeBytes)}（${res.sizeBytes} B）`),
              res.sha256 ? kvCell('SHA-256', res.sha256, { wide: true, mono: true }) : null,
            ),
            res.details.length ? details.wrapper : null,
          );
        } catch (err) {
          app.reportError('文件探测失败', err);
        }
      }),
  });

  /* 2. byte-calc */
  let calcUnit: ByteUnit = 'MiB';
  let calcSeq = 0;
  let calcTimer: ReturnType<typeof setTimeout> | null = null;
  const calcValue = textInput({ value: '4096', mono: true, ariaLabel: '数值', placeholder: '支持小数与 0x 十六进制' });
  const calcUnitSel = selectControl<ByteUnit>({
    ariaLabel: '单位',
    value: calcUnit,
    className: 'ck-calc-unit-select',
    options: BYTE_UNITS.map((u) => ({ value: u.id, label: u.label })),
    onChange: (v) => {
      calcUnit = v;
      runCalc();
    },
  });
  const calcResult = h('div', { class: 'ck-calc-result' });
  const calcCell = (unit: string, value: string, derived = false): HTMLElement =>
    h(
      'button',
      { class: ['ck-calc-cell', derived && 'is-derived'], attrs: { type: 'button', title: `点击复制 ${value}` }, on: { click: () => copy(value) } },
      h('span', { class: 'ck-calc-unit', text: unit }),
      h('span', { class: 'ck-calc-value tabular-nums cv-mono', text: value }),
    );
  function renderCalc(res: ByteCalcResponse | null): void {
    if (!res) {
      setChildren(calcResult, placeholder('calculator', '请输入有效的非负数值', '支持十进制、小数、千分位分组与 0x 前缀十六进制'));
      return;
    }
    setChildren(
      calcResult,
      h(
        'div',
        { class: 'ck-calc-grid' },
        res.formatted.map((f) => calcCell(f.unit, f.value)),
        calcCell('4K 对齐（B）', String(res.aligned4k), true),
        calcCell('1 MiB 对齐（B）', String(res.aligned1m), true),
        calcCell('十六进制', res.hex, true),
      ),
    );
  }
  function runCalc(): void {
    const value = calcValue.value;
    renderCalc(computeByteCalc(value, calcUnit));
    if (calcTimer) clearTimeout(calcTimer);
    if (app.store.get().backend !== 'online') return;
    const seq = ++calcSeq;
    calcTimer = setTimeout(() => {
      void app.api
        .byteCalc({ value, unit: calcUnit })
        .then((res) => {
          if (seq === calcSeq && res && typeof res.bytes === 'number') renderCalc(res);
        })
        .catch(() => {
          /* keep the local result when the backend is unavailable */
        });
    }, 280);
  }
  calcValue.addEventListener('input', runCalc);
  const PRESETS: readonly { label: string; value: string; unit: ByteUnit }[] = [
    { label: '4 KiB 块', value: '4', unit: 'KiB' },
    { label: '1 MiB', value: '1', unit: 'MiB' },
    { label: '64 MiB', value: '64', unit: 'MiB' },
    { label: '1 GiB', value: '1', unit: 'GiB' },
    { label: '8 GiB', value: '8', unit: 'GiB' },
    { label: 'super 8.5 GiB', value: '9126805504', unit: 'B' },
  ];
  const presets = h(
    'div',
    { class: 'ck-calc-presets', attrs: { role: 'group', 'aria-label': '常用数值' } },
    h('span', { class: 'cv-field-label', text: '常用数值' }),
    PRESETS.map((p) =>
      h(
        'button',
        {
          class: 'cv-pill',
          attrs: { type: 'button' },
          on: {
            click: () => {
              setInputValue(calcValue, p.value);
              calcUnit = p.unit;
              calcUnitSel.set(p.unit);
              runCalc();
            },
          },
        },
        p.label,
      ),
    ),
  );
  runCalc();

  /* 3. merge-sparse */
  const mergeInputs: string[] = [];
  const mergeList = h('div', { class: 'ck-path-chips' });
  const mergeCount = badge('0 个分段', 'neutral');
  const renderMergeList = (): void => {
    mergeCount.textContent = `${mergeInputs.length} 个分段`;
    setChildren(
      mergeList,
      mergeInputs.length
        ? mergeInputs.map((p, i) =>
            h(
              'span',
              { class: 'ck-path-chip' },
              h('span', { class: 'ck-path-chip-index tabular-nums', text: String(i + 1) }),
              h('span', { class: 'cv-mono ck-path-chip-text', text: p, attrs: { title: p } }),
              button({
                icon: 'x',
                size: 'sm',
                variant: 'ghost',
                title: '移除',
                onClick: () => {
                  mergeInputs.splice(i, 1);
                  renderMergeList();
                },
              }),
            ),
          )
        : placeholder('merge', '尚未添加分段', '按顺序添加 system.img_sparsechunk.0、.1 等分段文件，至少需要两个'),
    );
  };
  renderMergeList();
  const addSegments = button({
    icon: 'plus',
    label: '添加分段',
    size: 'sm',
    onClick: () =>
      void withBusy(addSegments, async () => {
        const paths = await app.pick({ kind: 'files', title: '选择 Sparse 分段文件' });
        for (const p of paths) if (!mergeInputs.includes(p)) mergeInputs.push(p);
        mergeInputs.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
        renderMergeList();
      }),
  });
  const mergeOut = pathControl({
    ariaLabel: '合并输出路径',
    placeholder: '输出镜像路径',
    pick: () => app.pickOne({ kind: 'save', title: '保存合并后的镜像', defaultName: 'merged.img' }),
  });
  const mergeDelete = switchRow({ label: '合并后删除分段文件', description: '合并成功后移除全部输入分段', checked: false, compact: true, tone: 'danger' });
  const mergeBtn = button({
    icon: 'merge',
    label: '开始合并',
    variant: 'primary',
    onClick: () =>
      void withBusy(mergeBtn, async () => {
        if (mergeInputs.length < 2) return app.toast('请至少添加两个分段文件', 'warning');
        const out = mergeOut.get();
        if (!out) return app.toast('请选择输出路径', 'warning');
        if (!online()) return;
        if (mergeDelete.get()) {
          const ok = await confirmDialog({ title: '合并后删除分段文件', message: '合并成功后将删除以下分段文件。', details: mergeInputs, confirmText: '确认并合并' });
          if (!ok) return;
        }
        await app.submitJob(`合并 ${mergeInputs.length} 个 Sparse 分段`, () =>
          app.api.mergeSparse({ inputPaths: [...mergeInputs], outputPath: out, deleteSource: mergeDelete.get() }),
        );
      }),
  });

  /* 4. trim-raw */
  const trimIn = pathControl({ ariaLabel: '待裁剪镜像路径', placeholder: 'Raw 镜像路径', pick: pickFile('选择 Raw 镜像', ['img', 'bin']) });
  const trimOut = pathControl({
    ariaLabel: '裁剪输出路径',
    placeholder: '留空则原地裁剪',
    pick: () => app.pickOne({ kind: 'save', title: '保存裁剪后的镜像', defaultName: 'trimmed.img' }),
  });
  const trimAlign = selectControl<string>({
    ariaLabel: '对齐粒度',
    value: '4096',
    options: [
      { value: '0', label: '不对齐' },
      { value: '512', label: '512 B 扇区' },
      { value: '4096', label: '4 KiB 块' },
      { value: '1048576', label: '1 MiB' },
    ],
  });
  const trimBtn = button({
    icon: 'scissors',
    label: '开始裁剪',
    variant: 'primary',
    onClick: () =>
      void withBusy(trimBtn, async () => {
        const input = trimIn.get();
        if (!input) return app.toast('请选择待裁剪的镜像', 'warning');
        if (!online()) return;
        const output = trimOut.get();
        if (!output) {
          const ok = await confirmDialog({ title: '原地裁剪镜像', message: '未指定输出路径，将直接修改源文件尾部的零块。', details: [input], confirmText: '原地裁剪' });
          if (!ok) return;
        }
        const rawAlign = Number(trimAlign.get());
        const alignBytes = Number.isFinite(rawAlign) && rawAlign >= 0 ? rawAlign : 4096;
        await app.submitJob('裁剪 Raw 镜像尾部零块', () =>
          app.api.trimRaw({ inputPath: input, outputPath: output || undefined, alignBytes }),
        );
      }),
  });
  const step = (n: number, title: string, sub: string): HTMLElement =>
    h(
      'li',
      { class: 'ck-tool-step' },
      h('span', { class: 'ck-tool-step-index tabular-nums', text: String(n) }),
      h('span', { class: 'ck-tool-step-text' }, h('span', { class: 'ck-tool-step-title', text: title }), h('span', { class: 'ck-tool-step-sub', text: sub })),
    );
  const trimSteps = h(
    'div',
    { class: 'ck-tool-result' },
    h('span', { class: 'cv-field-label', text: '处理流程' }),
    h(
      'ol',
      { class: 'ck-tool-steps' },
      step(1, '扫描尾部零块', '从镜像末尾向前定位最后一个非零数据块'),
      step(2, '按粒度对齐', '裁剪后的大小向上对齐到所选粒度，保证块设备可挂载'),
      step(3, '写出结果', '指定输出路径时生成新镜像，留空则原地截断源文件'),
    ),
  );

  /* 5. fstab-edit */
  let fstabMode: FstabMode = 'inspect';
  const fstabPath = pathControl({ ariaLabel: 'fstab 文件路径', placeholder: 'vendor/etc/fstab.qcom', pick: pickFile('选择 fstab 文件') });
  const fstabSeg = segmented<FstabMode>({
    label: '处理模式',
    full: true,
    value: fstabMode,
    options: [
      { value: 'inspect', label: '仅检查' },
      { value: 'strip_avb', label: '移除 AVB 校验' },
      { value: 'strip_encryption', label: '移除强制加密' },
    ],
    onChange: (v) => (fstabMode = v),
  });
  const fstabDry = switchRow({ label: '仅预览（dry-run）', description: '不写入文件，只返回修改预览', checked: true, compact: true });
  const fstabResult = h('div', { class: 'ck-tool-result' }, placeholder('listChecks', '尚无预览', '执行后将在此显示变更行数与修改后的 fstab 内容'));
  const fstabBtn = button({
    icon: 'listChecks',
    label: '执行',
    variant: 'primary',
    onClick: () =>
      void withBusy(fstabBtn, async () => {
        const path = fstabPath.get();
        if (!path) return app.toast('请选择 fstab 文件', 'warning');
        if (!online()) return;
        const dryRun = fstabDry.get() || fstabMode === 'inspect';
        if (!dryRun) {
          const ok = await confirmDialog({ title: '写入 fstab 修改', message: '将直接修改该 fstab 文件，建议先使用预览模式确认变更。', details: [path], confirmText: '写入修改' });
          if (!ok) return;
        }
        try {
          const res = await app.api.fstabEdit({ path, mode: fstabMode, dryRun });
          setChildren(
            fstabResult,
            h('div', { class: 'cv-chip-list' }, badge(`${res.changedLines} 行变更`, res.changedLines > 0 ? 'warning' : 'success'), badge(dryRun ? '预览' : '已写入', dryRun ? 'info' : 'success')),
            codeBlock(res.preview, '预览', copy),
          );
          if (!dryRun) app.log('info', `已修改 fstab：${path}（${res.changedLines} 行）`);
        } catch (err) {
          app.reportError('fstab 处理失败', err);
        }
      }),
  });

  /* 6. selinux-audit & te2cil */
  type SeMode = 'audit' | 'te2cil';
  let seMode: SeMode = 'audit';
  const seInput = textArea({ rows: 6, ariaLabel: 'SELinux 输入', placeholder: 'avc: denied { read } for pid=1234 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file' });
  const seResult = h('div', { class: 'ck-tool-result' });
  const seIdle = (): void => {
    setChildren(
      seResult,
      seMode === 'audit'
        ? h('div', { class: 'ck-code-pair' }, codeBlock(null, 'TE 规则', copy), codeBlock(null, 'CIL 规则', copy))
        : codeBlock(null, 'CIL 输出', copy),
    );
  };
  const seSeg = segmented<SeMode>({
    label: 'SELinux 工具',
    full: true,
    value: seMode,
    options: [
      { value: 'audit', label: 'AVC 日志转规则' },
      { value: 'te2cil', label: 'TE 转 CIL' },
    ],
    onChange: (v) => {
      seMode = v;
      seInput.placeholder =
        v === 'audit'
          ? 'avc: denied { read } for pid=1234 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file'
          : 'allow init vendor_file:file { read open getattr };';
      seIdle();
    },
  });
  seIdle();
  const seBtn = button({
    icon: 'code',
    label: '转换',
    variant: 'primary',
    onClick: () =>
      void withBusy(seBtn, async () => {
        const text = seInput.value.trim();
        if (!text) return app.toast('请输入需要转换的内容', 'warning');
        if (!online()) return;
        try {
          if (seMode === 'audit') {
            const res = await app.api.selinuxAudit(text);
            setChildren(
              seResult,
              h('div', { class: 'cv-chip-list' }, badge(`${res.ruleCount} 条规则`, 'accent')),
              h('div', { class: 'ck-code-pair' }, codeBlock(res.teRules, 'TE 规则', copy), codeBlock(res.cilRules, 'CIL 规则', copy)),
            );
          } else {
            const res = await app.api.te2cil(text);
            setChildren(seResult, codeBlock(res.cilText, 'CIL 输出', copy));
          }
        } catch (err) {
          app.reportError('SELinux 转换失败', err);
        }
      }),
  });

  /* 7. mpk-inspect */
  const mpkPath = pathControl({ ariaLabel: 'MPK 插件路径', placeholder: '选择 .mpk 插件归档', pick: pickFile('选择 MPK 插件', ['mpk', 'zip']) });
  const mpkResult = h('div', { class: 'ck-tool-result' }, placeholder('puzzle', '尚未检查归档', '选择 MPK 插件后点击检查，将列出条目、原始大小与压缩率'));
  const mpkBtn = button({
    icon: 'puzzle',
    label: '检查',
    variant: 'primary',
    onClick: () =>
      void withBusy(mpkBtn, async () => {
        const path = mpkPath.get();
        if (!path) return app.toast('请选择 MPK 文件', 'warning');
        if (!online()) return;
        try {
          const res = await app.api.mpkInspect(path);
          renderMpk(res.entries ?? []);
        } catch (err) {
          app.reportError('MPK 检查失败', err);
        }
      }),
  });
  function renderMpk(entries: MpkEntry[]): void {
    if (entries.length === 0) {
      setChildren(mpkResult, placeholder('puzzle', '归档为空', '该 MPK 插件中没有可列出的条目'));
      return;
    }
    const t = tableShell({
      caption: 'MPK 归档条目',
      maxHeight: '420px',
      columns: [{ label: '条目' }, { label: '原始大小', className: 'col-num' }, { label: '压缩后', className: 'col-num' }, { label: '压缩率', className: 'col-num' }],
    });
    t.tbody.replaceChildren(
      ...entries.map((e) => {
        const compressed = typeof e.compressedBytes === 'number' && Number.isFinite(e.compressedBytes) ? e.compressedBytes : null;
        const ratio = compressed !== null && e.sizeBytes > 0 ? `${Math.round((compressed / e.sizeBytes) * 100)}%` : '--';
        return h(
          'tr',
          null,
          h('th', { attrs: { scope: 'row' }, class: 'cv-mono col-wrap', text: e.name }),
          h('td', { class: 'col-num tabular-nums', text: formatBytes(e.sizeBytes) }),
          h('td', { class: 'col-num tabular-nums', text: formatBytes(compressed) }),
          h('td', { class: 'col-num tabular-nums', text: ratio }),
        );
      }),
    );
    const total = entries.reduce((s, e) => s + e.sizeBytes, 0);
    setChildren(mpkResult, h('div', { class: 'cv-chip-list' }, badge(`${entries.length} 个条目`, 'accent'), badge(`合计 ${formatBytes(total)}`)), t.wrapper);
  }

  /* ------------------------------------------------- Tool registry */
  const TOOLS: readonly ToolDef[] = [
    {
      id: 'inspect',
      icon: 'inspect',
      title: '文件格式与元数据探测',
      short: '识别格式并读取头部元数据',
      sub: '识别镜像格式，读取头部元数据与 SHA-256 校验值',
      body: [h('div', { class: 'ck-tool-row' }, inspectPath.root, inspectBtn), inspectResult],
    },
    {
      id: 'byte-calc',
      icon: 'calculator',
      title: '字节与分区对齐换算器',
      short: '单位、扇区与 4K 块即时换算',
      sub: '十进制、二进制单位、扇区与 4K 块即时换算，点击任一结果即可复制',
      body: [h('div', { class: 'ck-tool-row ck-calc-input' }, calcValue, calcUnitSel.el), presets, calcResult],
    },
    {
      id: 'merge-sparse',
      icon: 'merge',
      title: '分段 Sparse 镜像合并',
      short: '合并 sparsechunk 分段文件',
      sub: '将 sparsechunk 分段按顺序合并为单个镜像',
      body: [
        h('div', { class: 'ck-tool-row' }, h('span', { class: 'cv-field-label', text: '输入分段' }), mergeCount, h('span', { class: 'ck-spacer' }), addSegments),
        h('div', { class: 'ck-tool-result' }, mergeList),
        field('输出路径', mergeOut.root),
        mergeDelete.root,
      ],
      foot: { hint: jobHint, action: mergeBtn },
    },
    {
      id: 'trim-raw',
      icon: 'scissors',
      title: 'Raw 镜像尾部零块裁剪',
      short: '移除镜像尾部空白零块',
      sub: '移除镜像末尾的空白零块以缩小体积',
      body: [
        field('输入镜像', trimIn.root),
        h('div', { class: 'cv-form-grid' }, field('输出路径', trimOut.root), field('对齐粒度', trimAlign.el)),
        trimSteps,
      ],
      foot: { hint: jobHint, action: trimBtn },
    },
    {
      id: 'fstab-edit',
      icon: 'listChecks',
      title: 'fstab 配置检查与清理',
      short: '检查挂载项并清理 AVB 与加密',
      sub: '检查挂载项，清理 AVB 校验与强制加密选项',
      body: [field('fstab 文件', fstabPath.root), field('处理模式', fstabSeg.root), fstabDry.root, fstabResult],
      foot: { hint: '建议先以预览模式确认变更，再关闭预览写入文件', action: fstabBtn },
    },
    {
      id: 'selinux',
      icon: 'shield',
      title: 'SELinux 规则转换',
      short: 'AVC 日志转规则，TE 转 CIL',
      sub: '从 AVC 拒绝日志生成 allow 规则，或将 TE 语句转换为 CIL',
      body: [seSeg.root, field('输入内容', seInput), seResult],
      foot: { hint: '规则仅供参考，请结合 neverallow 约束审阅后再写入策略', action: seBtn },
    },
    {
      id: 'mpk-inspect',
      icon: 'puzzle',
      title: 'MPK 插件归档检查',
      short: '列出插件包内脚本与资源',
      sub: '列出插件包内的脚本与资源条目及压缩率',
      body: [h('div', { class: 'ck-tool-row' }, mpkPath.root, mpkBtn), mpkResult],
    },
  ];

  /* ---------------------------------------- Master-detail workbench */
  const tabs = new Map<ToolId, HTMLButtonElement>();
  const panels = new Map<ToolId, HTMLElement>();
  const list = h('div', { class: 'ck-tool-list', attrs: { role: 'tablist', 'aria-orientation': 'vertical', 'aria-label': '实用工具' } });
  const canvas = h('div', { class: 'cv-card ck-tool-canvas' });

  for (const def of TOOLS) {
    const tab = h(
      'button',
      {
        class: 'ck-tool-tab',
        attrs: { type: 'button', role: 'tab', id: `tooltab-${def.id}`, 'aria-controls': `tool-${def.id}`, 'aria-selected': 'false', title: def.title },
        data: { tool: def.id },
        on: { click: () => select(def.id) },
      },
      h('span', { class: 'ck-tool-tab-icon' }, icon(def.icon, { size: 17 })),
      h('span', { class: 'ck-tool-tab-text' }, h('span', { class: 'ck-tool-tab-title', text: def.title }), h('span', { class: 'ck-tool-tab-sub', text: def.short })),
    );
    tabs.set(def.id, tab);
    list.append(tab);

    const panel = h(
      'section',
      { class: 'ck-tool-panel', attrs: { id: `tool-${def.id}`, role: 'tabpanel', 'aria-labelledby': `tooltab-${def.id}`, hidden: true } },
      h('header', { class: 'ck-tool-panel-head' }, cardHead({ icon: def.icon, title: def.title, sub: def.sub, level: 'h2' })),
      h('div', { class: 'ck-tool-panel-body' }, def.body),
      def.foot
        ? h('footer', { class: 'ck-tool-panel-foot' }, h('span', { class: 'ck-tool-panel-hint' }, icon('info', { size: 14 }), h('span', { text: def.foot.hint })), def.foot.action)
        : null,
    );
    panels.set(def.id, panel);
    canvas.append(panel);
  }

  list.addEventListener('keydown', (ev) => {
    const ids = TOOLS.map((t) => t.id);
    const current = ids.indexOf(active);
    let next = current;
    if (ev.key === 'ArrowDown' || ev.key === 'ArrowRight') next = (current + 1) % ids.length;
    else if (ev.key === 'ArrowUp' || ev.key === 'ArrowLeft') next = (current - 1 + ids.length) % ids.length;
    else if (ev.key === 'Home') next = 0;
    else if (ev.key === 'End') next = ids.length - 1;
    else return;
    ev.preventDefault();
    const id = ids[next];
    if (id) {
      select(id);
      tabs.get(id)?.focus();
    }
  });

  const rail = h(
    'nav',
    { class: 'cv-card-quiet ck-tool-rail', attrs: { 'aria-label': '工具列表' } },
    h('div', { class: 'ck-rail-head' }, h('h2', { class: 'cv-card-title', text: '工具箱' }), badge(String(TOOLS.length), 'neutral')),
    list,
    h('div', { class: 'ck-rail-foot' }, h('p', { class: 'ck-rail-hint' }, icon('info', { size: 13 }), h('span', { text: '字节换算可离线使用，其余工具需连接后端' }))),
  );

  const stored = localStorage.getItem(ACTIVE_KEY);
  let active: ToolId = TOOLS.some((t) => t.id === stored) ? (stored as ToolId) : 'inspect';

  function select(id: ToolId): void {
    active = id;
    localStorage.setItem(ACTIVE_KEY, id);
    for (const [tid, tab] of tabs) {
      const on = tid === id;
      tab.setAttribute('aria-selected', String(on));
      tab.tabIndex = on ? 0 : -1;
      const panel = panels.get(tid);
      if (panel) panel.hidden = !on;
    }
  }
  select(active);

  const root = h('div', { class: 'ck-tools' }, rail, canvas);
  return { root };
}
