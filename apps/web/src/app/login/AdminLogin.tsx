"use client";

import Image from "next/image";
import { useState, type FormEvent } from "react";

function errorMessage(status: number, setup: boolean) {
  if (status === 429) return "시도가 많아요. 잠시 후 다시 시도해 주세요.";
  if (status === 401)
    return setup ? "인증이 만료됐어요. 다시 확인해 주세요." : "아이디 또는 비밀번호를 확인해 주세요.";
  if (status === 409) return "이미 사용 중인 아이디예요.";
  if (status === 422 && setup) return "아이디나 쉬운 단어, 반복을 피해서 15자 이상 입력해 주세요.";
  if (status === 400 && setup) return "아이디 형식을 확인해 주세요.";
  return "지금은 연결할 수 없어요. 잠시 후 다시 시도해 주세요.";
}

const field =
  "mt-2 h-13 w-full rounded-xl border border-gray-200 bg-white px-4 text-base font-normal text-gray-950 outline-none transition focus:border-teal-600 focus:ring-2 focus:ring-teal-600/10";
const secondary = "mt-3 min-h-11 px-4 text-sm font-medium text-gray-500 hover:text-gray-900";

export default function AdminLogin({
  callbackUrl,
  verified = false,
  error,
}: {
  callbackUrl: string;
  verified?: boolean;
  error?: string | null;
}) {
  const [step, setStep] = useState<"login" | "verify" | "setup">(verified ? "setup" : "login");
  const [message, setMessage] = useState(error);
  const [busy, setBusy] = useState(false);
  const setup = step === "setup";
  const back = `/login?callbackUrl=${encodeURIComponent(callbackUrl)}`;
  const intent = `?intent=admin-setup&callbackUrl=${encodeURIComponent(callbackUrl)}`;

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || step === "verify") return;
    const form = new FormData(event.currentTarget);
    const login_id = String(form.get("login_id") ?? "").trim();
    const password = String(form.get("password") ?? "");
    if (setup && !/^[a-zA-Z0-9][a-zA-Z0-9._-]{3,39}$/.test(login_id))
      return setMessage("아이디는 영문이나 숫자로 시작해 주세요.");
    if (setup && password !== form.get("confirm")) return setMessage("두 비밀번호가 달라요.");
    setMessage(null);
    setBusy(true);
    try {
      const response = await fetch(`/auth/admin/${step}`, {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-Mazimi-Csrf": "1" },
        body: JSON.stringify({ login_id, password }),
        cache: "no-store",
        redirect: "error",
      });
      if (response.status === 204) {
        window.location.replace(callbackUrl);
        return;
      }
      if (setup && response.status === 401) setStep("verify");
      setMessage(errorMessage(response.status, setup));
    } catch {
      setMessage(errorMessage(0, setup));
    }
    setBusy(false);
  }

  return (
    <main className="flex min-h-dvh items-center justify-center bg-white p-6">
      <section className="w-full max-w-[344px] pb-8 text-center" aria-labelledby="admin-login">
        <Image
          src="/mazimi-favicon.png"
          width={64}
          height={64}
          className="mx-auto mb-5 rounded-2xl"
          unoptimized
          alt=""
        />
        <h1 id="admin-login" className="mb-8 text-[27px] font-bold tracking-tight text-gray-900">
          {step === "login" ? "마지미 관리자" : "관리자 계정 설정"}
        </h1>
        {step === "verify" ? (
          <>
            <p className="-mt-4 mb-6 text-[15px] leading-6 text-gray-600">
              아이디와 비밀번호를 만들거나 변경하려면
              <br />
              기존 관리자 계정으로 본인 확인을 해 주세요.
            </p>
            {message && (
              <p className="mb-4 text-sm text-red-700" role="alert">
                {message}
              </p>
            )}
            {(["kakao", "google"] as const).map((provider) => (
              <a
                key={provider}
                href={`/auth/login/${provider}${intent}`}
                className="mb-3 flex min-h-13 items-center justify-center rounded-xl border border-gray-200 bg-white text-[15px] font-semibold text-gray-900 hover:bg-gray-50"
              >
                {provider === "kakao" ? "카카오로 본인 확인" : "Google로 본인 확인"}
              </a>
            ))}
          </>
        ) : (
          <form method="post" onSubmit={submit} className="space-y-5 text-left">
            <label className="block text-sm font-semibold text-gray-800">
              아이디
              <input
                className={field}
                name="login_id"
                autoComplete="username"
                autoCapitalize="none"
                spellCheck={false}
                required
                maxLength={40}
                aria-describedby={setup ? "id-help" : undefined}
              />
              {setup && (
                <span id="id-help" className="mt-1.5 block text-[13px] font-normal text-gray-500">
                  영문, 숫자, 점(.), 하이픈(-), 밑줄(_) 4~40자
                </span>
              )}
            </label>
            <label className="block text-sm font-semibold text-gray-800">
              비밀번호
              <input
                className={field}
                name="password"
                type="password"
                autoComplete={setup ? "new-password" : "current-password"}
                required
                minLength={setup ? 15 : 1}
                maxLength={256}
                aria-describedby={setup ? "password-help" : undefined}
              />
              {setup && (
                <span id="password-help" className="mt-1.5 block text-[13px] font-normal text-gray-500">
                  아이디를 제외하고 15~128자
                </span>
              )}
            </label>
            {setup && (
              <label className="block text-sm font-semibold text-gray-800">
                비밀번호 확인
                <input
                  className={field}
                  name="confirm"
                  type="password"
                  autoComplete="new-password"
                  maxLength={256}
                  required
                />
              </label>
            )}
            {message && (
              <p className="text-sm leading-5 text-red-700" role="alert">
                {message}
              </p>
            )}
            <button
              type="submit"
              disabled={busy}
              className="mt-1 min-h-14 w-full rounded-2xl bg-teal-600 text-base font-semibold text-white transition hover:bg-teal-700 disabled:opacity-60"
            >
              {busy ? "확인 중…" : setup ? "저장하고 로그인" : "로그인"}
            </button>
          </form>
        )}
        {step === "login" ? (
          <button
            className={secondary}
            onClick={() => {
              setMessage(null);
              setStep("verify");
            }}
          >
            계정 설정
          </button>
        ) : (
          <a className={`inline-flex items-center ${secondary}`} href={back}>
            로그인으로 돌아가기
          </a>
        )}
      </section>
    </main>
  );
}
