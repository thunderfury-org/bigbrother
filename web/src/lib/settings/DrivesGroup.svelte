<script lang="ts">
  import type { DriveAuthStatus } from '../api';
  import {
    sectionReloadBadge,
    type DirtySectionsMap,
    type DriveAuthMap,
    type DriveDraft,
    type DriveModalTarget,
  } from '../settingsState';
  import DrivesSection from './DrivesSection.svelte';
  import './settings.css';

  interface Props {
    driveDrafts: DriveDraft[];
    activeDriveModal: DriveModalTarget | null;
    pendingRestartSections: readonly string[];
    dirtyMap: DirtySectionsMap;
    dirtyDrives: Record<string, boolean>;
    savingDrives: Record<string, boolean>;
    deletingDriveId: string | null;
    reorderingDrives: boolean;
    refreshing?: boolean;
    driveErrors: Record<string, string>;
    driveFieldErrors: Record<string, Record<string, string>>;
    driveAuthMap: DriveAuthMap;
    createDriveDraft: DriveDraft | null;
    createDriveDirty: boolean;
    creatingDrive: boolean;
    createDriveError: string;
    createDriveFieldErrors: Record<string, string>;
    onOpenDriveModal: (target: DriveModalTarget) => void;
    onCloseDriveModal: (discardDirty?: boolean) => void;
    onOpenCreateDrive: () => void;
    onSubmitCreateDrive: (e: SubmitEvent) => void;
    onDriveAuthAction: (driveId: string, action: 'test' | 'reauthorize' | 'clear') => void;
    onDriveQrStatus?: (
      driveId: string,
      status: DriveAuthStatus | null,
      confirmed: boolean,
    ) => void | Promise<void>;
    onMoveDrive: (index: number, direction: 'up' | 'down') => void;
    onDeleteDrive: (driveId: string) => void;
    onSubmitDrive: (driveId: string, e: SubmitEvent) => void;
    onResetDrive: (driveId: string) => void;
  }

  let {
    driveDrafts = $bindable(),
    activeDriveModal,
    pendingRestartSections,
    dirtyMap,
    dirtyDrives,
    savingDrives,
    deletingDriveId,
    reorderingDrives,
    refreshing = false,
    driveErrors,
    driveFieldErrors,
    driveAuthMap,
    createDriveDraft = $bindable(),
    createDriveDirty,
    creatingDrive,
    createDriveError,
    createDriveFieldErrors,
    onOpenDriveModal,
    onCloseDriveModal,
    onOpenCreateDrive,
    onSubmitCreateDrive,
    onDriveAuthAction,
    onDriveQrStatus,
    onMoveDrive,
    onDeleteDrive,
    onSubmitDrive,
    onResetDrive,
  }: Props = $props();
</script>

<DrivesSection
  bind:driveDrafts
  {activeDriveModal}
  badge={sectionReloadBadge('drives', pendingRestartSections)}
  anyDriveDirty={dirtyMap.drives}
  {dirtyDrives}
  {savingDrives}
  {deletingDriveId}
  {reorderingDrives}
  disabled={refreshing}
  {driveErrors}
  {driveFieldErrors}
  {driveAuthMap}
  bind:createDraft={createDriveDraft}
  createDirty={createDriveDirty}
  {creatingDrive}
  createError={createDriveError}
  createFieldErrors={createDriveFieldErrors}
  {onOpenDriveModal}
  {onCloseDriveModal}
  onOpenCreate={onOpenCreateDrive}
  onSubmitCreate={onSubmitCreateDrive}
  onAuthAction={onDriveAuthAction}
  onQrStatus={onDriveQrStatus}
  {onMoveDrive}
  {onDeleteDrive}
  {onSubmitDrive}
  {onResetDrive}
/>
