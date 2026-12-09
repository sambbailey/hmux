import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { PlanStage } from '../api.service';
import { PlanStagesComponent } from './plan-stages.component';

@Component({ imports: [PlanStagesComponent], template: `<hmx-plan-stages [stage]="stage()" />` })
class Host {
  readonly stage = signal<PlanStage>('talk');
}

function render(stage: PlanStage): HTMLElement[] {
  const f = TestBed.createComponent(Host);
  f.componentInstance.stage.set(stage);
  f.detectChanges();
  return Array.from((f.nativeElement as HTMLElement).querySelectorAll('span'));
}

describe('PlanStagesComponent', () => {
  it('approve lights the Approve pill and marks the rest done', () => {
    const pills = render('approve');
    expect(pills.map((p) => p.textContent)).toEqual(['Talk', 'Design', 'Plan', 'Approve']);
    expect(pills[3].classList.contains('now')).toBe(true);
    for (const p of pills.slice(0, 3)) expect(p.classList.contains('done')).toBe(true);
  });

  it('plan lights the Plan pill', () => {
    const pills = render('plan');
    expect(pills[2].classList.contains('now')).toBe(true);
    expect(pills[3].classList.contains('now')).toBe(false);
  });

  it('approved also lights the last pill', () => {
    expect(render('approved')[3].classList.contains('now')).toBe(true);
  });
});
