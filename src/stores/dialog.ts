import { Store } from '../lib/store';

export interface ConfirmRequest {
  title: string;
  body: string;
  confirmLabel: string;
  cancelLabel: string;
  danger: boolean;
}

interface DialogState {
  request: ConfirmRequest | null;
  resolve: ((value: boolean) => void) | null;
}

export const dialogStore = new Store<DialogState>({ request: null, resolve: null });

/** Asks the user to confirm an action. Resolves to `false` when dismissed. */
export function confirmDialog(request: Partial<ConfirmRequest> & { title: string; body: string }): Promise<boolean> {
  return new Promise((resolve) => {
    dialogStore.set({
      request: { confirmLabel: 'Confirm', cancelLabel: 'Cancel', danger: false, ...request },
      resolve,
    });
  });
}

export function resolveDialog(value: boolean): void {
  const { resolve } = dialogStore.get();
  dialogStore.set({ request: null, resolve: null });
  resolve?.(value);
}
