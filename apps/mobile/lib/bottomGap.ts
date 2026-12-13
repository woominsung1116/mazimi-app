import { Platform } from 'react-native';

// 하단 고정 바 아래 여백. 안드로이드는 화면이 내비게이션 바 아래까지 그려져서 바 높이 위에 여백을 더함
export const bottomGap = (inset: number, gap: number) => (Platform.OS === 'android' ? inset + gap : Math.max(inset, gap));
