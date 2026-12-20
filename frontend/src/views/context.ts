import type { AppController, TabId } from '../core/app';
import type { ThemeController } from '../core/theme';
import type { IconName } from '../ui/icons';

export interface ViewContext {
  app: AppController;
  theme: ThemeController;
  switchTab(id: TabId): void;
}

export interface View {
  root: HTMLElement;
  onShow?(): void;
}

export interface TabDef {
  id: TabId;
  label: string;
  icon: IconName;
  title: string;
  sub: string;
}

export const TABS: readonly TabDef[] = [
  { id: 'overview', label: '概览', icon: 'overview', title: '工作区概览', sub: '当前项目、设备档案与存储分布' },
  { id: 'projects', label: '项目与分区', icon: 'projects', title: '项目与分区', sub: '管理项目、导入固件并解包或打包分区镜像' },
  { id: 'packaging', label: '打包中心', icon: 'packaging', title: '打包中心', sub: 'Super 动态分区、镜像格式转换与卡刷包封装' },
  { id: 'apks', label: '应用管理', icon: 'apks', title: '应用管理', sub: '浏览、精简与恢复已解包分区中的预装应用' },
  { id: 'tools', label: '实用工具', icon: 'tools', title: '实用工具', sub: '格式探测、字节换算、镜像处理与 SELinux 辅助' },
  { id: 'settings', label: '设置与工具链', icon: 'settings', title: '设置与工具链', sub: '工作目录、并发策略与外部工具可用性' },
];
