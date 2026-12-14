import { bootstrapApplication } from '@angular/platform-browser';
import { appConfig } from './app/app.config';
import { AppComponent } from './app/app.component';
import { applyTheme, readStoredPair, readStoredTheme, resolveTheme, systemPrefersDark } from './app/theme';

// Before Angular boots, so the first paint is already the right theme (CSP forbids an inline script).
applyTheme(resolveTheme(readStoredTheme(), systemPrefersDark(), readStoredPair()));

bootstrapApplication(AppComponent, appConfig).catch((err) => console.error(err));
