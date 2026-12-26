import { bootstrapApplication } from '@angular/platform-browser';
import { appConfig } from './app/app.config';
import { AppComponent } from './app/app.component';
import { loadTerminalFont } from './app/terminal-font';
import { applyTheme, readStoredPair, readStoredTheme, resolveTheme, systemPrefersDark } from './app/theme';

// Before Angular boots, so the first paint is already the right theme (CSP forbids an inline script).
applyTheme(resolveTheme(readStoredTheme(), systemPrefersDark(), readStoredPair()));

// Early, so the first terminal opens with its real cell size.
void loadTerminalFont();

bootstrapApplication(AppComponent, appConfig).catch((err) => console.error(err));
