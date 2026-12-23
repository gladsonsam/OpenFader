import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr/qr.dart';

import '../core/join_host.dart';
import '../core/remote_access.dart';
import '../ui/console.dart';
import '../widgets/remote_client_access.dart';

/// A code for another device to join with. Nothing on it moves while codes come
/// and go.
class JoinHostPage extends StatefulWidget {
  final JoinHostStore store;
  const JoinHostPage({super.key, required this.store});

  @override
  State<JoinHostPage> createState() => _JoinHostPageState();
}

class _JoinHostPageState extends State<JoinHostPage> {
  bool _browser = false;

  JoinHostStore get store => widget.store;

  /// The part of the choice that is a mix, or that is channels.
  Set<String> _chosen({required bool source}) => {
    for (final t in store.access?.targets ?? const <RemoteControlTarget>[])
      if (t.source == source && store.strips.contains(t.key)) t.key,
  };
  Set<String> get _sources => _chosen(source: true);
  String? get _mix => store.mixes
      .where((mix) => store.strips.contains(mix.key))
      .firstOrNull
      ?.key;

  @override
  void initState() {
    super.initState();
    store.open();
  }

  @override
  void dispose() {
    store.close();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: ConsolePalette.of(context).page,
    body: SafeArea(
      child: ListenableBuilder(
        listenable: store,
        builder: (context, _) => Column(
          children: [
            ConsoleControlBar(
              startAir: AppDesign.keyAir,
              endAir: AppDesign.keyAir,
              verticalPadding: AppDesign.toolbarVerticalPadding,
              child: Row(
                spacing: AppDesign.spaceSm,
                children: [
                  ConsoleIconButton(
                    label: 'Back',
                    onPressed: () => Navigator.pop(context),
                    child: const Icon(Icons.arrow_back),
                  ),
                  const Expanded(
                    child: ConsoleText(
                      'Add a device',
                      role: ConsoleTextRole.sectionTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  ConsoleIconButton(
                    label: 'Joined devices',
                    onPressed: store.access == null
                        ? null
                        : () => Navigator.of(context).push<void>(
                            MaterialPageRoute<void>(
                              builder: (_) => _DevicesPage(store),
                            ),
                          ),
                    child: const Icon(Icons.devices),
                  ),
                ],
              ),
            ),
            Expanded(
              child: LayoutBuilder(
                builder: (context, box) {
                  const gap = AppDesign.spaceMd;
                  final beside = box.maxWidth > box.maxHeight;
                  final side = beside
                      ? (box.maxHeight - 2 * gap - _CodeLine.height)
                            .clamp(0.0, box.maxWidth / 2 - 2 * gap)
                            .clamp(0.0, AppDesign.dialogMaxWidth)
                      : (box.maxWidth - 2 * gap).clamp(
                          0.0,
                          (box.maxHeight - 2 * gap) * .55,
                        );
                  final code = SizedBox(
                    width: side,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        SizedBox.square(dimension: side, child: _code()),
                        _CodeLine(store: store, browser: _browser),
                      ],
                    ),
                  );
                  final choices = ConstrainedBox(
                    constraints: const BoxConstraints(
                      maxWidth: AppDesign.dialogMaxWidth,
                    ),
                    child: _choices(context),
                  );
                  if (beside) {
                    return Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Padding(
                          padding: const EdgeInsets.all(gap),
                          child: code,
                        ),
                        Flexible(
                          child: SingleChildScrollView(
                            padding: const EdgeInsets.fromLTRB(
                              0,
                              gap,
                              gap,
                              gap,
                            ),
                            child: choices,
                          ),
                        ),
                      ],
                    );
                  }
                  return SingleChildScrollView(
                    padding: const EdgeInsets.all(gap),
                    child: Center(
                      child: Column(
                        children: [
                          code,
                          const SizedBox(height: AppDesign.spaceMd),
                          choices,
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
          ],
        ),
      ),
    ),
  );

  Widget _code() {
    if (store.access == null) {
      return _Empty(
        icon: Icons.qr_code_2,
        label: store.error ?? 'Making a code',
      );
    }
    if (_browser) {
      return store.webAddress != null
          ? _QrCode(store.webAddress!, label: 'Code with the web address')
          : _Empty(
              icon: Icons.language,
              label: store.error ?? store.webReason,
              action: store.webReason != null ? null : 'Start web access',
              onAction: store.busy ? null : store.startWebAccess,
            );
    }
    if (!store.appAccess) {
      return _Empty(
        icon: Icons.phonelink_lock,
        label: store.error,
        action: 'Allow other devices',
        onAction: store.busy ? null : store.startAppAccess,
      );
    }
    if (!store.complete) {
      return _Empty(
        icon: Icons.touch_app_outlined,
        label: _mix == null ? 'Choose a mix' : 'Choose channels',
      );
    }
    return Stack(
      fit: StackFit.expand,
      children: [
        if (store.link case final link?)
          _QrCode('$link', label: 'Join code for ${store.role.label}')
        else
          _Empty(icon: Icons.qr_code_2, label: store.error ?? 'Making a code'),
        if (store.joinedAt case final at?) _Joined(at, key: ValueKey(at)),
      ],
    );
  }

  Widget _choices(BuildContext context) {
    final p = ConsolePalette.of(context);
    final targets = store.access?.targets ?? const <RemoteControlTarget>[];
    final musician = store.role == RemoteRole.musician;
    final sources = [
      for (final t in targets)
        if (t.source) t,
    ];
    final mixes = store.mixes;
    Widget big(String label, IconData icon, bool on, VoidCallback onTap) =>
        Expanded(
          child: ConsoleKey(
            label: label,
            toggle: true,
            on: on,
            tone: ConsoleKeyTone.accent,
            expand: true,
            horizontalPadding: AppDesign.spaceXs,
            height: AppDesign.controlHeight + AppDesign.spaceLg,
            onPressed: onTap,
            glyph: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              spacing: AppDesign.spaceXs,
              children: [
                Icon(icon, size: AppDesign.iconSize),
                ConsoleFitText(
                  [label],
                  style: AppDesign.type(
                    AppDesign.body,
                    weight: FontWeight.w600,
                  ),
                ),
              ],
            ),
          ),
        );
    final mix = mixes.where((t) => t.key == _mix).firstOrNull;
    final chosen = _sources.length;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        Row(
          spacing: AppDesign.spaceXs,
          children: [
            big('App', Icons.phone_android, !_browser, () {
              setState(() => _browser = false);
            }),
            big('Browser', Icons.language, _browser, () {
              setState(() => _browser = true);
            }),
          ],
        ),
        // The browser signs in like any new device, so it has no role here.
        Visibility.maintain(
          visible: !_browser,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: [
              Row(
                spacing: AppDesign.spaceXs,
                children: [
                  for (final (role, icon) in const [
                    (RemoteRole.readOnly, Icons.visibility_outlined),
                    (RemoteRole.musician, Icons.headphones),
                    (RemoteRole.full, Icons.tune),
                  ])
                    big(
                      role.label,
                      icon,
                      store.role == role,
                      () => store.choose(role),
                    ),
                ],
              ),
              Visibility.maintain(
                visible: musician,
                child: Row(
                  spacing: AppDesign.spaceXs,
                  children: [
                    Expanded(
                      flex: 2,
                      child: Builder(
                        builder: (anchor) => ConsoleKey(
                          label: mix == null ? 'Mix' : store.labelOf(mix),
                          semanticLabel: mix == null
                              ? 'Mix, none'
                              : 'Mix, ${store.labelOf(mix)}',
                          icon: Icons.speaker_outlined,
                          expand: true,
                          trailing: const Icon(Icons.expand_more),
                          unavailableReason: 'No mix on this mixer',
                          onPressed: mixes.isEmpty
                              ? null
                              : () => _pickMix(anchor, mixes),
                        ),
                      ),
                    ),
                    Expanded(
                      child: Builder(
                        builder: (anchor) => ConsoleKey(
                          label: '$chosen',
                          semanticLabel: '$chosen channels',
                          icon: Icons.mic_none,
                          expand: true,
                          trailing: const Icon(Icons.expand_more),
                          unavailableReason: 'No channels on this mixer',
                          onPressed: sources.isEmpty
                              ? null
                              : () => _pickChannels(anchor),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              Visibility.maintain(
                visible: store.protectsNew,
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Icon(
                      Icons.lock_outline,
                      size: AppDesign.iconSize,
                      color: p.mutedText,
                    ),
                    const Expanded(
                      child: ConsoleText(
                        'Other new devices will start read only',
                        role: ConsoleTextRole.body,
                        tone: ConsoleTextTone.muted,
                        maxLines: 2,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Future<void> _pickMix(
    BuildContext anchor,
    List<RemoteControlTarget> mixes,
  ) async {
    final key = await showAnchoredMenu<String>(anchor, [
      for (final mix in mixes)
        CheckedPopupMenuItem(
          value: mix.key,
          checked: mix.key == _mix,
          child: Text(
            store.labelOf(mix),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (key == null || !mounted) return;
    store.chooseStrips({..._sources, ...store.mixStrips(key)});
  }

  void _pickChannels(BuildContext anchor) => showAnchoredPopover<void>(
    anchor,
    (_) => ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final sources = [
          for (final t
              in store.access?.targets ?? const <RemoteControlTarget>[])
            if (t.source) t,
        ];
        final chosen = _sources;
        final all = chosen.length == sources.length;
        void change(Set<String> next) => store.chooseStrips({
          ...next,
          if (_mix case final mix?) ...store.mixStrips(mix),
        });

        return SingleChildScrollView(
          padding: const EdgeInsets.all(AppDesign.spaceMd),
          child: Wrap(
            spacing: AppDesign.spaceXs,
            runSpacing: AppDesign.spaceXs,
            children: [
              ConsoleKey(
                label: all ? 'None' : 'All',
                onPressed: () => change({
                  if (!all)
                    for (final t in sources) t.key,
                }),
              ),
              for (final source in sources)
                ConsoleKey(
                  label: store.labelOf(source),
                  toggle: true,
                  on: chosen.contains(source.key),
                  tone: ConsoleKeyTone.accent,
                  onPressed: () => change(
                    chosen.contains(source.key)
                        ? chosen.difference({source.key})
                        : {...chosen, source.key},
                  ),
                ),
            ],
          ),
        );
      },
    ),
  );
}

/// The name, the time that is left, and the link to copy.
class _CodeLine extends StatelessWidget {
  static const height = AppDesign.touchTarget + AppDesign.spaceSm;
  final JoinHostStore store;
  final bool browser;
  const _CodeLine({required this.store, required this.browser});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final link = browser || !store.complete ? null : store.link;
    final since = link == null ? null : store.since;
    final text = browser
        ? store.webAddress
        : link == null
        ? null
        : '${link.name} · ${link.hosts.first}';
    final copy = browser ? store.webAddress : link?.toString();
    final gone = since == null
        ? 1.0
        : DateTime.now().difference(since).inMilliseconds /
              store.lifetime.inMilliseconds;
    return SizedBox(
      height: height,
      child: Column(
        children: [
          SizedBox(
            height: AppDesign.spaceXs,
            child: since == null
                ? null
                : TweenAnimationBuilder<double>(
                    key: ValueKey(since),
                    tween: Tween(begin: 1 - gone.clamp(0, 1), end: 0),
                    duration: store.lifetime * (1 - gone.clamp(0, 1)),
                    builder: (context, left, _) => LinearProgressIndicator(
                      value: left,
                      color: p.accent,
                      backgroundColor: p.line,
                      semanticsLabel: 'Time left for this code',
                    ),
                  ),
          ),
          const SizedBox(height: AppDesign.spaceXs),
          Row(
            children: [
              Expanded(
                child: ConsoleText(
                  text ?? '',
                  role: ConsoleTextRole.body,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              Visibility.maintain(
                visible: copy != null,
                child: ConsoleIconButton(
                  label: browser ? 'Copy web address' : 'Copy join link',
                  onPressed: copy == null
                      ? null
                      : () async {
                          await Clipboard.setData(ClipboardData(text: copy));
                          if (context.mounted) {
                            showConsoleFeedback(context, 'Copied');
                          }
                        },
                  child: const Icon(Icons.copy),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _Empty extends StatelessWidget {
  final IconData icon;
  final String? label, action;
  final VoidCallback? onAction;
  const _Empty({
    required this.icon,
    required this.label,
    this.action,
    this.onAction,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Container(
      padding: const EdgeInsets.all(AppDesign.spaceLg),
      decoration: BoxDecoration(
        color: p.panel,
        borderRadius: AppDesign.radius,
        border: Border.all(color: p.line),
      ),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        spacing: AppDesign.spaceMd,
        children: [
          Icon(icon, size: AppDesign.space2xl * 2, color: p.mutedText),
          if (label case final label?)
            Flexible(
              child: ConsoleText(
                label,
                role: ConsoleTextRole.body,
                tone: ConsoleTextTone.muted,
                textAlign: TextAlign.center,
                maxLines: 4,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          if (action case final action?)
            ConsoleButton(
              label: action,
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.regular,
              onPressed: onAction,
            ),
        ],
      ),
    );
  }
}

/// Over the next code for a moment after the last one was used.
class _Joined extends StatelessWidget {
  final DateTime at;
  const _Joined(this.at, {super.key});

  static const _shown = Duration(seconds: 3);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    // Less when the page is built again, as when the device turns.
    final left = _shown - DateTime.now().difference(at);
    if (left <= Duration.zero) return const SizedBox();
    return IgnorePointer(
      child: TweenAnimationBuilder<double>(
        tween: Tween(begin: left.inMilliseconds / 1000, end: 0),
        duration: left,
        builder: (context, left, child) => left == 0
            ? const SizedBox()
            : Opacity(opacity: left.clamp(0, 1), child: child),
        child: Semantics(
          liveRegion: true,
          child: Container(
            decoration: BoxDecoration(
              color: p.accentFill,
              borderRadius: AppDesign.radius,
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(
                  Icons.check,
                  size: AppDesign.space2xl * 3,
                  color: p.onAccent,
                ),
                Text(
                  'Joined',
                  style: AppDesign.type(
                    AppDesign.sectionTitle,
                    weight: FontWeight.w600,
                    color: p.onAccent,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Always dark on light, as cameras read it best.
class _QrCode extends StatefulWidget {
  final String data, label;
  const _QrCode(this.data, {required this.label});

  @override
  State<_QrCode> createState() => _QrCodeState();
}

class _QrCodeState extends State<_QrCode> {
  late QrImage _image = _make();
  QrImage _make() => QrImage(
    QrCode(
      payload: QrPayload.fromString(widget.data),
      errorCorrectLevel: QrErrorCorrectLevel.low,
    ),
  );

  @override
  void didUpdateWidget(_QrCode old) {
    super.didUpdateWidget(old);
    if (old.data != widget.data) _image = _make();
  }

  @override
  Widget build(BuildContext context) => Semantics(
    image: true,
    label: widget.label,
    child: CustomPaint(
      size: Size.infinite,
      painter: _QrPainter(
        _image,
        ink: ConsolePalette.qrInk,
        paper: ConsolePalette.qrPaper,
      ),
    ),
  );
}

class _QrPainter extends CustomPainter {
  final QrImage image;
  final Color ink, paper;
  const _QrPainter(this.image, {required this.ink, required this.paper});

  /// The empty edge a camera needs, in modules.
  static const _edge = 4;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRRect(
      AppDesign.radius.toRRect(Offset.zero & size),
      Paint()..color = paper,
    );
    final count = image.moduleCount;
    final module = size.shortestSide / (count + 2 * _edge);
    final start = Offset(
      (size.width - module * count) / 2,
      (size.height - module * count) / 2,
    );
    final path = Path();
    for (var y = 0; y < count; y++) {
      for (var x = 0; x < count; x++) {
        if (!image.isDark(y, x)) continue;
        var end = x + 1;
        while (end < count && image.isDark(y, end)) {
          end++;
        }
        path.addRect(
          Rect.fromLTRB(
            start.dx + x * module,
            start.dy + y * module,
            start.dx + end * module,
            start.dy + (y + 1) * module,
          ),
        );
        x = end;
      }
    }
    // Not smoothed, so no light lines show between the modules.
    canvas.drawPath(
      path,
      Paint()
        ..color = ink
        ..isAntiAlias = false,
    );
  }

  @override
  bool shouldRepaint(_QrPainter old) =>
      old.image != image || old.ink != ink || old.paper != paper;
}

/// Every device that joined, with what it can do.
class _DevicesPage extends StatelessWidget {
  final JoinHostStore store;
  const _DevicesPage(this.store);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Scaffold(
      backgroundColor: p.page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: store,
          builder: (context, _) => Column(
            children: [
              ConsoleControlBar(
                startAir: AppDesign.keyAir,
                verticalPadding: AppDesign.toolbarVerticalPadding,
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    ConsoleIconButton(
                      label: 'Back',
                      onPressed: () => Navigator.pop(context),
                      child: const Icon(Icons.arrow_back),
                    ),
                    const Expanded(
                      child: ConsoleText(
                        'Joined devices',
                        role: ConsoleTextRole.sectionTitle,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
              Expanded(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(AppDesign.spaceMd),
                  child: Center(
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(
                        maxWidth: AppDesign.dialogMaxWidth,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          if (store.access case final view?)
                            RemoteClientAccess(
                              view: view,
                              busy: store.busy,
                              onApply: store.applyAccess,
                              onRevoke: store.removeDevice,
                            ),
                          if (store.error case final error?)
                            Text(error, style: TextStyle(color: p.amber)),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
