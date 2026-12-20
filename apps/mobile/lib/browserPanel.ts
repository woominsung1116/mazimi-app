import type { WebStage } from './applicationWeb';

export type PanelMode = 'card' | 'expanded' | 'collapsed';
export function panelStatus(stage: WebStage, manual: boolean, atLogin: boolean, information: boolean, loading: boolean) {
  if (stage === 'outside') return '외부 브라우저 필요';
  if (loading) return '기관 화면 여는 중';
  if (atLogin) return '직접 로그인';
  if (information) return '안내 확인 중';
  if (manual) return '직접 진행 중';
  return {
    looking: '신청서 찾는 중', form: '신청서 확인', identity: '본인인증 필요',
    payment: '결제 확인 필요', submit: '직접 제출 필요', manual: '직접 확인 필요',
  }[stage];
}

// Shrinking the panel never changes the web address or the actor allowed to
// interact with it. Once handed over, minimising cannot restart inspection.
export function stepBack(mode: PanelMode): PanelMode {
  return mode === 'expanded' ? 'card' : 'collapsed';
}
