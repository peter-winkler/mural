import { useEffect, useState } from 'react';
import { getThemeColors, type GtkThemeColors } from '@/types/tauri';

/**
 * Hook to fetch GTK theme colors and apply them as CSS variables.
 * This allows the app to automatically match the user's GTK theme.
 */
export function useGtkTheme() {
  const [colors, setColors] = useState<GtkThemeColors | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const loadTheme = async () => {
      try {
        const themeColors = await getThemeColors();
        setColors(themeColors);
        applyThemeColors(themeColors);
        console.log('GTK theme loaded:', themeColors.theme_name);
      } catch (err) {
        console.error('Failed to load GTK theme:', err);
        setError(err instanceof Error ? err.message : 'Unknown error');
      } finally {
        setLoading(false);
      }
    };

    loadTheme();
  }, []);

  return { colors, loading, error };
}

/**
 * Apply GTK theme colors as CSS custom properties on :root
 */
function applyThemeColors(colors: GtkThemeColors) {
  const root = document.documentElement;

  // Map GTK theme colors to our CSS variables
  root.style.setProperty('--color-background', colors.background);
  root.style.setProperty('--color-background-secondary', colors.background_secondary);
  root.style.setProperty('--color-surface', colors.surface);
  root.style.setProperty('--color-surface-hover', colors.surface_hover);
  root.style.setProperty('--color-surface-active', lightenColor(colors.surface_hover, 0.05));
  root.style.setProperty('--color-border', colors.border);
  root.style.setProperty('--color-border-subtle', colors.surface);
  root.style.setProperty('--color-foreground', colors.foreground);
  root.style.setProperty('--color-foreground-secondary', colors.foreground_secondary);
  root.style.setProperty('--color-foreground-muted', colors.foreground_muted);
  root.style.setProperty('--color-accent', colors.accent);
  root.style.setProperty('--color-accent-hover', lightenColor(colors.accent, 0.1));
  root.style.setProperty('--color-accent-muted', dimColor(colors.accent, 0.7));
  root.style.setProperty('--color-accent-foreground', getContrastColor(colors.accent));
  root.style.setProperty('--color-success', colors.success);
  root.style.setProperty('--color-warning', colors.warning);
  root.style.setProperty('--color-error', colors.error);
}

/**
 * Lighten a hex color by a percentage
 */
function lightenColor(hex: string, percent: number): string {
  const cleanHex = hex.replace('#', '');
  const r = parseInt(cleanHex.substring(0, 2), 16);
  const g = parseInt(cleanHex.substring(2, 4), 16);
  const b = parseInt(cleanHex.substring(4, 6), 16);

  const newR = Math.min(255, Math.round(r + (255 - r) * percent));
  const newG = Math.min(255, Math.round(g + (255 - g) * percent));
  const newB = Math.min(255, Math.round(b + (255 - b) * percent));

  return `#${newR.toString(16).padStart(2, '0')}${newG.toString(16).padStart(2, '0')}${newB.toString(16).padStart(2, '0')}`;
}

/**
 * Dim/desaturate a color
 */
function dimColor(hex: string, factor: number): string {
  const cleanHex = hex.replace('#', '');
  const r = parseInt(cleanHex.substring(0, 2), 16);
  const g = parseInt(cleanHex.substring(2, 4), 16);
  const b = parseInt(cleanHex.substring(4, 6), 16);

  const mid = 128;
  const newR = Math.round(r * factor + mid * (1 - factor));
  const newG = Math.round(g * factor + mid * (1 - factor));
  const newB = Math.round(b * factor + mid * (1 - factor));

  return `#${newR.toString(16).padStart(2, '0')}${newG.toString(16).padStart(2, '0')}${newB.toString(16).padStart(2, '0')}`;
}

/**
 * Get a contrasting color (dark or light) for text on a given background
 */
function getContrastColor(hex: string): string {
  const cleanHex = hex.replace('#', '');
  const r = parseInt(cleanHex.substring(0, 2), 16);
  const g = parseInt(cleanHex.substring(2, 4), 16);
  const b = parseInt(cleanHex.substring(4, 6), 16);

  // Calculate relative luminance
  const luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255;

  // Return dark or light based on luminance
  return luminance > 0.5 ? '#232634' : '#eff1f5';
}
