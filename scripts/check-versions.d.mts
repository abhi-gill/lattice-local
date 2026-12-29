export function cargoTomlVersion(text: string): string;
export function cargoLockVersion(text: string, name: string): string;
export function versions(root?: string): Record<string, string>;
export function check(root?: string, opts?: { tag?: string }): string[];
