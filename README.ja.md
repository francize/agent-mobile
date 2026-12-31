<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**Skydive をパーソナル AI エージェントとして使い、Mac から USB 接続の iPhone や Android を声で操作。マウスで直接操作したり、内蔵 MCP サーバーで Claude Code や Codex に接続したりできます。**

**iOS 18+** と **Android 8+** に対応

[**Mac 版をダウンロード**](https://agentmobile.run/ja/download/) · Windows 版は近日公開 · [公式サイト](https://agentmobile.run/ja/)

[Skydive](https://agentmobile.run/ja/skydive) · [接続ガイド · MCP](https://agentmobile.run/ja/mcp) · [Claude Code](https://agentmobile.run/ja/mcp/claude-code) · [Codex](https://agentmobile.run/ja/mcp/codex) · [プライバシー](https://agentmobile.run/ja/privacy) · [対応環境](https://agentmobile.run/ja/compatibility)

[简体中文](README.md) · [English](README.en.md) · **日本語**

<a href="https://agentmobile.run/ja/#films"><img src="docs/media/skydive.ja.webp" width="720" alt="左は実機の映像、右は同時に動く AgentMobile のウインドウ。「メモを開いて、仕事の帰りに給油することを追加して」と頼むと、Skydive がメモを開き、チェックリストに書き込みます"></a>

<sub>左は実機の映像で、早送りはしていません。音声は中国語です。右は AgentMobile のウインドウを同じ時間に合わせて再現したものです。<a href="https://agentmobile.run/ja/#films">公式サイトで音声つきで見る</a></sub>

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

## スマホはそのまま、Mac に仮想画面をもうひとつ

Android スマホに、外部ディスプレイのような仮想画面を追加できます。スマホで小説を読んでいる間に、Skydive や Claude Code が仮想画面で WeChat を開き、タップし、文字を入力します。[公式サイトでデモを見る](https://agentmobile.run/ja/#virtual)

ミラーリング中に、上部のバーの「Virtual」をクリックすると開きます。スマホにホームアプリは入れません。実験的な機能のため、次の点にご注意ください。

- Android 16 以降をおすすめします。それより前では、アプリを表示するだけになったり、スマホでの文字入力が途切れたりすることがあります。使えるかどうかは機種やアプリにもよります。これまでの確認は、主に OPPO の 1 機種です。
- 2 つの画面は、アプリ、アカウント、データを共有します。アプリの複製ではありません。仮想画面を閉じると、保存していない内容が失われることがあります。
- 仮想画面の WeChat での文字入力には、Android 16、WeChat 8.0.79、小さな[専用キーボード](docs/android.md#微信草稿与主屏优先)（中国語）が必要です。アプリがインストールを提案するので、同意してからスマホで確認してください。いつものキーボードは変わりません。スマホで入力している間、AI は終わるまで待ちます。入力のたびに、スマホのフォーカスを短い間使います。
- Skydive は仮想画面でどのアプリも開き、タップやスワイプができます。文字入力は今のところ WeChat だけです。

## 必要なもの

- macOS 15 以降の Mac。Apple シリコンと Intel のどちらでも使えます。Windows 版は近日公開です。
- iPhone（iOS 18 以降）または Android のスマホ（Android 8 以降）。デベロッパモード（開発者モード）をオンにし、USB ケーブルでつなぎます。
- Skydive を使うには、macOS 26 以降と、Skydive を使える ChatGPT アカウント（Plus や Pro など）が必要です。最新の条件は [OpenAI の説明](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)をご覧ください。

## インストール

[公式サイト](https://agentmobile.run/ja/#download)または [Releases](https://github.com/francize/agent-mobile/releases) から、お使いのチップに合う Mac 版をダウンロードします。`arm64` は Apple シリコン用、`x86_64` は Intel 用です。まだ Apple の公証を受けていないため、はじめて開くときにブロックされたら、「システム設定」→「プライバシーとセキュリティ」で「このまま開く」をクリックしてください。アプリの表示は英語と中国語です。

自分でビルドすることもできます。`make run` は最初に必要なツールを調べ、足りないもののインストール方法を表示します。

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # スマホがないときは make demo で iPhone のシミュレーションを開けます
```

## はじめての接続

iPhone の手順は画像付きで説明しています：[iPhone をはじめて接続する](docs/iphone-setup.md)（中国語）。

1. スマホのデベロッパモード（開発者モード）をオンにします。
   - iPhone：「設定」→「プライバシーとセキュリティ」→「デベロッパモード」。この項目がないときは、先に次の 2 つの手順を済ませてから、アプリで「Show Option」をクリックします。オンにすると iPhone の再起動が必要です。再起動後にロックを解除し、もう一度確認してパスコードを入力すると有効になります。
   - Android：開発者向けオプションで「USB デバッグ」をオンにします。Mac に adb がないときは、アプリがインストール方法を案内します。
2. ケーブルをつないでスマホのロックを解除し、アプリの案内に沿って接続します。スマホ側で「信頼」または「許可」をタップします。
3. iPhone をつなぐと、macOS がカメラへのアクセスを確認します。許可してください。macOS は USB でつないだ iPhone の画面をカメラとして扱います。Mac のカメラは使いません。
4. [デベロッパディスクイメージ](#デベロッパディスクイメージ)が必要だと表示されたら、「Install」をクリックします。

## Claude Code や Codex にスマホを使わせる

<div align="center">

<a href="https://agentmobile.run/ja/#agents"><img src="docs/media/claude-code.webp" width="720" alt="左は Claude Code、右は AgentMobile に映した iPhone。中国語で「iPhone でフリーボードを開いて、黄色いアヒルを描き、その下に『バグの話を聞かせて』と書いて」と頼むと、Claude Code がフリーボードを開き、アヒルを描いて文字を入れます"></a>

<sub>実機の iPhone で一度に録画し、2 倍速にしています。最初に出る許可のカードは以前のバージョンのもので、今は接続するだけで使えます。</sub>

</div>

MCP に対応したエージェントは、ミラーリング中のスマホを見て操作できます。画面上の部品の読み取り、タップ、スワイプ、文字入力、アプリの起動とインストール、ログとクラッシュ記録の読み取りができます。必要なコマンドはアプリに入っています。

1. AgentMobile を「アプリケーション」フォルダに入れて開き、ミラーリングを始めます。
2. 下のバーの「MCP」をクリックし、使うエージェントのコマンドをコピーします。ターミナルで実行してから、エージェントを再起動します。コマンドは次のとおりです。

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

3. あとはエージェントに頼むだけです。接続したエージェントは、確認なしでスマホを使えます。

Android は、ミラーリングとタッチ操作ができれば使えます。iPhone には、自分の証明書で署名した [Runner](docs/runner.md)（中国語）も必要です。なくても、ミラーリングとタッチ操作はそのまま使えます。

- **止めるには**、パソコン上のスマホの画面をクリックするか、「Stop」をクリックします。スマホに直接触れてもエージェントは止まりません。
- **止めたあと**は、エージェントがもう一度スマホを使おうとすると、「Refuse」「View Only」「Allow Control」のどれにするかを確認します。エージェントを再起動すると、確認はなくなります。
- 3 分間呼び出しがないと、エージェントは待機し、画面を見なくなります。次の呼び出しで自動的に再開しますが、その間に画面を操作していた場合は先に確認します。
- アプリを移動したら、コマンドをコピーし直してください。以前に `agent-mobile` を追加していた場合は、[先に削除](docs/mcp.md#接入)（中国語）してください。

## プライバシーとリスク

- **Skydive を使わないとき**、画面と操作は USB だけを通ります。スクリーンショットと画面収録は `~/Pictures/AgentMobile` に保存されます。アプリに統計やテレメトリはなく、ログに画面、クリップボード、デバイスの識別子、認証情報は含まれません。
- **Skydive へのログイン**は、ブラウザで開く OpenAI のページで行います。認証情報は `~/.sky4iphone/auth.json` に保存され、読めるのは自分だけです。ログイン中は、認証情報とアカウント ID を ChatGPT に定期的に送り、残りの利用枠を確認します。画面や指示は含みません。ログアウトすると止まります。
- **Skydive の実行中**は、スマホの画面、あなたの指示、操作の結果が OpenAI に送られます。画面のまわりが青く光っている間は、画面が送られているか、外部のエージェントが画面を見られる状態です。マイクは最初はオフで、オンにすると音声も送られます。
- **パソコン上のスマホの画面をクリックすると、操作を取り戻せます。** AI はすぐに止まり、画面と音声の送信も止まります。スマホに直接触れても AI は止まりません。再開すると、オンだったマイクも元に戻ります。停止ボタンは操作を止めてマイクを切るだけで、画面は送られ続けます。操作バーを閉じるとセッションが終わります。
- **外部のエージェントは、接続すると確認なしでスマホを使えます。** スマホを操作でき、画面、画面上の文字、アプリの一覧、ログ、クラッシュ記録も取得でき、通常はそれを自分のモデルの提供元に送ります。接続できるのは追加したエージェントだけではなく、この Mac であなたのアカウントで動くすべてのプログラムです。エージェントが画面を見られる間は、画面のまわりが光り、下に名前が表示されます。使わせたくないときは、アプリを終了するか、スマホとの接続を切ってください。
- **操作は確認なしで実行されます。** Skydive も外部のエージェントも同じです。毎回確認するのは、アプリのインストールと削除だけです。支払い、パスワード、メッセージの送信は任せないでください。通知のプレビューも先にオフにしてください。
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

Apple が開発者向けに提供している iPhone のシステムコンポーネントで、Mac から iPhone を操作するときに使います。ミラーリングだけなら不要です。Xcode 27 に iPhone をつなぐと自動で入ります。入っていないときは、アプリで「Install」をクリックします。

- Mac に Xcode 27 のイメージがあれば、それを使います。ないときは、確認のうえで、第三者のリポジトリ [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) から約 20 MB をダウンロードし、ファイルを検証します。ダウンロードは一度だけです。
- インストールにはインターネット接続が必要です。署名のため、iPhone のチップ ID が Apple に送られます。この通信は暗号化されません。
- iOS 26 以前の iPhone では、再起動するたびに「Install」をもう一度クリックします。
- イメージが古いと表示されたときは、古い Xcode を終了してから「Replace」をクリックします。その Xcode で実行中のデバッグは中断されます。

うまく入らないときは、iPhone を再起動してもう一度試してください。それでも動かないときは、[`probe`](docs/development.md#单独调试-helper)（中国語）でスマホの状態を確認できます。

## さらに詳しく

中国語：[アーキテクチャ](docs/architecture.md) · [操作の設計](docs/design.md) · [プロトコル](docs/protocol.md) · [外部エージェント（MCP）](docs/mcp.md) · [iPhone の Runner](docs/runner.md) · [開発ガイド](docs/development.md) · [Android](docs/android.md) · [検証記録](docs/verification.md)

## オープンソースと商用ライセンス

AgentMobile は [AGPL-3.0-only](LICENSE) の条件に従って商用利用できます。非公開製品への組み込みや OEM 配布などで別の条件が必要な場合は、[商用ライセンス](LICENSING.md) について [@Huaibro](https://x.com/Huaibro) にご相談ください。v0.0.2 など、MIT で公開済みのバージョンには引き続き MIT が適用されます。

第三者のコンポーネントは [NOTICE.md](NOTICE.md) にあります。このプロジェクトは OpenAI、Apple、Google とは関係ありません。
