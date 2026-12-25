<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**パソコンから iPhone や Android を操作。マウスで直接、または OpenAI の Skydive にひとこと伝えるだけ。**

[**Mac 版をダウンロード**](https://agentmobile.run/#download) · Windows 版は近日公開 · [公式サイト](https://agentmobile.run)

[简体中文](README.md) · [English](README.en.md) · **日本語**

<a href="https://agentmobile.run/#films"><img src="docs/media/skydive.ja.webp" width="720" alt="左は実機の映像、右は同時に動く AgentMobile のウインドウ。「メモを開いて、仕事の帰りに給油することを追加して」と頼むと、Skydive がメモを開き、チェックリストに書き込みます"></a>

<sub>左は実機の映像で、早送りはしていません。音声は中国語です。右は AgentMobile のウインドウを同じ時間に合わせて再現したものです。<a href="https://agentmobile.run/#films">公式サイトで音声つきで見る</a></sub>

</div>

> [!IMPORTANT]
> Skydive は任意の機能です。ChatGPT の非公開インターフェースを使うため、アカウントに関するリスクがあり、操作は確認なしで実行されます。[使う前にお読みください](#プライバシーとリスク)。自分で操作するだけなら ChatGPT へのログインは不要です。

## 自分で動かしても、ぴったりついてくる

<div align="center">

| iPhone | Android |
| :---: | :---: |
| <img src="docs/media/iphone.webp" width="260" alt="トラックパッドをなぞると iPhone のページがめくれ、iPhone に触れるとパソコンの画面も同時に動きます"> | <img src="docs/media/android.webp" width="260" alt="トラックパッドをなぞると Android のスマホが動き、スマホをなぞるとパソコンの画面も同時に動きます"> |

</div>

USB ケーブルでつなぎます。スマホにアプリは入れません。パソコンでクリック、ドラッグ、スクロールすると、スマホがすぐに動きます。スマホを直接なぞれば、パソコンの画面も動きます。⌘V での文字の貼り付け（日本語も可）、スクリーンショット、画面収録もできます。

## 必要なもの

- macOS 15 以降の Mac。Apple シリコンと Intel のどちらでも使えます。Windows 版は近日公開です。
- iPhone（iOS 18 以降）または Android のスマホ（Android 8 以降）。デベロッパモード（開発者モード）をオンにし、USB ケーブルでつなぎます。
- Skydive を使うには、macOS 26 以降と、Skydive を使える ChatGPT アカウント（Plus や Pro など）が必要です。最新の条件は [OpenAI の説明](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)をご覧ください。

## インストール

[公式サイト](https://agentmobile.run/#download)から、お使いのチップに合う Mac 版をダウンロードします。まだ Apple の公証を受けていないため、はじめて開くときにブロックされたら、「システム設定」→「プライバシーとセキュリティ」で「このまま開く」をクリックしてください。アプリの表示は英語と中国語です。

自分でビルドすることもできます。`make run` は最初に必要なツールを調べ、足りないもののインストール方法を表示します。

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # スマホがないときは make demo で iPhone のシミュレーションを開けます
```

## はじめての接続

1. スマホのデベロッパモード（開発者モード）をオンにします。
   - iPhone：一度 Xcode 27 につないでから、「設定」→「プライバシーとセキュリティ」でオンにします。Xcode がない場合は[こちら](#デベロッパディスクイメージ)。
   - Android：開発者向けオプションで「USB デバッグ」をオンにします。Mac に adb がないときは、アプリがインストール方法を案内します。
2. ケーブルをつないでスマホのロックを解除し、アプリの案内に沿って接続します。スマホ側で「信頼」または「許可」をタップします。
3. iPhone をつなぐと、macOS がカメラへのアクセスを確認します。許可してください。macOS は USB でつないだ iPhone の画面をカメラとして扱います。Mac のカメラは使いません。

## プライバシーとリスク

- **Skydive を使わないとき**、画面と操作は USB だけを通ります。スクリーンショットと画面収録は `~/Pictures/AgentMobile` に保存されます。アプリに統計やテレメトリはなく、ログに画面、クリップボード、デバイスの識別子、認証情報は含まれません。
- **Skydive へのログイン**は、ブラウザで開く OpenAI のページで行います。認証情報は `~/.sky4iphone/auth.json` に保存され、読めるのは自分だけです。ログイン中は、認証情報とアカウント ID を ChatGPT に定期的に送り、残りの利用枠を確認します。画面や指示は含みません。ログアウトすると止まります。
- **Skydive の実行中**は、スマホの画面、あなたの指示、操作の結果が OpenAI に送られます。画面のまわりが青く光っている間は、画面が送られています。マイクは最初はオフで、オンにすると音声も送られます。
- **パソコン上のスマホの画面をクリックすると、操作を取り戻せます。** AI はすぐに止まり、画面と音声の送信も止まります。スマホに直接触れても AI は止まりません。再開すると、オンだったマイクも元に戻ります。停止ボタンは操作を止めてマイクを切るだけで、画面は送られ続けます。操作バーを閉じるとセッションが終わります。
- **操作は確認なしで実行されます。** 支払い、パスワード、メッセージの送信は任せないでください。通知のプレビューも先にオフにしてください。
- **アカウントに関するリスクは利用者の負担です。** Skydive には ChatGPT の非公開インターフェースを通して接続し、ログインには OpenAI の Codex コマンドラインツールのクライアント ID を使います。OpenAI はこの使い方を提供も承認もしていません。いつ使えなくなってもおかしくなく、利用規約に反する可能性もあります。
- **利用枠とネットワーク**：Pro などのプランでは、Skydive は Codex、ChatGPT Work と利用枠を共有します。操作中も聞き取り中も消費し、だれも話していなくても減ります。画面と音声はシステムのプロキシを通らないため、OpenAI に直接つながるネットワークが必要です。
- 貼り付けると、スマホのクリップボードは上書きされます。

## Apple の「iPhoneミラーリング」との違い

| | AgentMobile | Apple「iPhoneミラーリング」 |
| --- | --- | --- |
| 対応するスマホ | iPhone と Android | iPhone のみ |
| 使用中のスマホ | ロック解除のまま。スマホとパソコンを同時に操作できます | ロックが必要。解除すると終了します |
| Apple Account | 同じでなくてもかまいません | 両方で同じアカウント、2 ファクタ認証も必要 |
| 接続 | USB ケーブルのみ | ワイヤレス |
| iPhone を操作する準備 | デベロッパモードと[デベロッパディスクイメージ](#デベロッパディスクイメージ) | 不要 |
| スマホの音 | パソコンでは鳴りません | Mac で鳴ります |

<sub>「iPhoneミラーリング」の条件は <a href="https://support.apple.com/120421">Apple サポート</a>によります（2026 年 12 月に確認）。</sub>

## デベロッパディスクイメージ

Apple が開発者向けに提供している iPhone のシステムコンポーネントで、Mac から iPhone を操作するときに使います。Xcode 27 に iPhone をつなぐと自動で入るので、ふだんは気にしなくてかまいません。ミラーリングだけなら不要です。アプリに「ない」「古い」と表示されたときは、次のようにします。

- **Xcode 27 がある場合**：iPhone を再起動し、もう一度 Xcode につなぎます。
- **Xcode 27 がない場合**：外部ツールの [pymobiledevice3](https://github.com/doronz88/pymobiledevice3) を使います。`pipx install pymobiledevice3` を実行したあと、状況に合うものを一つ選びます。
  - デベロッパモードのスイッチが見つからない：`pymobiledevice3 amfi reveal-developer-mode`
  - イメージがない：`pymobiledevice3 mounter auto-mount`
  - イメージが古い：`pymobiledevice3 mounter auto-mount --replace`。そのイメージを使っている Xcode のデバッグは中断されます

pymobiledevice3 はイメージをダウンロードし、デバイスの識別子を Apple の署名サーバーに送ります。終わったら、アプリで「Recheck」をクリックします。それでも動かないときは、[`probe`](docs/development.md#单独调试-helper)（中国語）でスマホの状態を確認できます。

## さらに詳しく

中国語：[アーキテクチャ](docs/architecture.md) · [操作の設計](docs/design.md) · [プロトコル](docs/protocol.md) · [開発ガイド](docs/development.md) · [Android](docs/android.md) · [検証記録](docs/verification.md)

コードは [MIT ライセンス](LICENSE)です。第三者のコンポーネントは [NOTICE.md](NOTICE.md) にあります。このプロジェクトは OpenAI、Apple、Google とは関係ありません。
