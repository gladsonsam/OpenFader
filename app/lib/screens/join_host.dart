import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr/qr.dart';

import '../core/join_host.dart';
import '../core/remote_access.dart';
import '../core/steady_clock.dart';
import '../mixer/components/toolbar.dart' show MixerBarFrame;
import '../mixer/design.dart' show mixerType;
import '../ui/console.dart';
import '../widgets/remote_client_access.dart';

/// A code for another device to join with. Nothing on it moves while codes come
/// and go.
class JoinHostPage extends StatefulWidget {
  final JoinHostStore store;

  /// Whether channels can be chosen on the mixer. The page then closes with
  /// [StripsAsked].
  final bool onStrips;

  /// The page opens again after that. The strips are the answer.
  final StripsAsked? answer;
  const JoinHostPage({
    super.key,
    required this.store,
    this.onStrips = false,
    this.answer,
  });

  @override
  State<JoinHostPage> createState() => _JoinHostPageState();
}

class _JoinHostPageState extends State<JoinHostPage> {
  bool _browser = false;

  /// Least height of a choice, and the widest code on a large screen.
  static const _choiceHeight = AppDesign.controlHeight + AppDesign.spaceLg;
  static const _widest = AppDesign.touchTarget * 9;

  /// Under this the choices are lower, so that the code has room.
  static const _roomy = AppDesign.touchTarget * 16;

  /// A camera reads a code of this height with the line under it.
  static const _leastCode = AppDesign.touchTarget * 4 + _CodeLine.height;

  JoinHostStore get store => widget.store;

  /// The part of the choice that is a mix, or that is channels.
  Set<String> _chosen({required bool source}) => {
    for (final t in store.access?.targets ?? const <RemoteControlTarget>[])
      if (t.source == source && store.strips.contains(t.key)) t.key,
  };
  Set<String> get _sources => _chosen(source: true);
  List<RemoteControlTarget> get _chosenMixes => [
    for (final mix in store.mixes)
      if (store.strips.contains(mix.key)) mix,
  ];

  /// Null while none is chosen.
  String? get _mixLabel => switch (_chosenMixes) {
    [] => null,
    [final mix] => store.labelOf(mix),
    _ => 'Every mix',
  };

  @override
  void initState() {
    super.initState();
    final answer = widget.answer;
    store.open(keep: answer != null);
    if (answer == null) return;
    if (answer.device == null) {
      store.chooseStrips({
        ...answer.chosen,
        ...store.strips.difference(answer.from),
      });
    } else {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _devices(answer);
      });
    }
  }

  Future<void> _devices([StripsAsked? answer]) async {
    final asked = await Navigator.of(context).push<StripsAsked>(
      MaterialPageRoute<StripsAsked>(
        builder: (_) =>
            _DevicesPage(store, onStrips: widget.onStrips, answer: answer),
      ),
    );
    if (asked != null && mounted) Navigator.pop(context, asked);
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
            _Bar(
              'Add device',
              actions: [
                ConsoleIconButton(
                  label: 'Joined devices',
                  filled: true,
                  onPressed: store.access == null ? null : _devices,
                  child: const Icon(Icons.devices),
                ),
              ],
            ),
            Expanded(
              child: LayoutBuilder(
                builder: (context, box) {
                  const gap = AppDesign.spaceMd;
                  final room = box.maxHeight - 2 * gap;
                  final beside = box.maxWidth > box.maxHeight;
                  final locked = _locked();
                  final code = ConsoleSections(
                    children: [
                      Expanded(child: _code()),
                      if (store.access != null && store.complete)
                        _CodeLine(store: store, browser: _browser),
                    ],
                  );
                  // Without a code only as high as what it says.
                  Widget panel(double height) => locked != null
                      ? ConsoleSections(children: [locked])
                      : SizedBox(height: height, child: code);
                  // Room for the code and the line under it.
                  double around(double side) =>
                      side.floorToDouble() + _CodeLine.height + 1;
                  if (beside) {
                    return SingleChildScrollView(
                      padding: const EdgeInsets.all(gap),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        spacing: gap,
                        children: [
                          Expanded(
                            child: panel(
                              math.min(
                                room.floorToDouble(),
                                around(
                                  math.min(
                                    _widest,
                                    (box.maxWidth - 3 * gap) / 2,
                                  ),
                                ),
                              ),
                            ),
                          ),
                          Expanded(child: _choices(context)),
                        ],
                      ),
                    );
                  }
                  // The code gets what is left under the choices, so they
                  // stay where they are.
                  return CustomScrollView(
                    slivers: [
                      SliverPadding(
                        padding: const EdgeInsets.fromLTRB(gap, gap, gap, 0),
                        sliver: SliverToBoxAdapter(
                          child: _choices(
                            context,
                            tight: box.maxHeight < _roomy,
                          ),
                        ),
                      ),
                      SliverLayoutBuilder(
                        builder: (context, sliver) => SliverPadding(
                          padding: const EdgeInsets.all(gap),
                          sliver: SliverToBoxAdapter(
                            child: panel(
                              math.max(
                                _leastCode,
                                math.min(
                                  sliver.viewportMainAxisExtent -
                                      sliver.precedingScrollExtent -
                                      2 * gap,
                                  around(box.maxWidth - 2 * gap),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    ),
  );

  /// What the code on the page holds.
  String? get _shown => _browser ? store.webLink : store.link?.toString();

  /// What has to be allowed before there is a code, or null.
  Widget? _locked() {
    if (store.access == null) return null;
    if (_browser && store.webAddress == null) {
      return _Empty(
        icon: Icons.language,
        label:
            store.error ??
            store.webReason ??
            store.webProblem ??
            'Opens the mixer in a browser on this network',
        action: store.webReason != null ? null : 'Start web access',
        onAction: store.busy ? null : store.startWebAccess,
      );
    }
    if (!_browser && !store.appAccess) {
      return _Empty(
        icon: Icons.phonelink_lock,
        label: store.error ??
            store.appProblem ??
            'Lets devices on this network join',
        action: 'Allow other devices',
        onAction: store.busy ? null : store.startAppAccess,
      );
    }
    return null;
  }

  Widget _code() {
    if (store.access == null) {
      return _Empty(
        icon: Icons.qr_code_2,
        label: store.error ?? 'Making a code',
      );
    }
    if (!store.complete) {
      final targets = store.access!.targets;
      return _Empty(
        icon: Icons.touch_app_outlined,
        label: store.mixes.isEmpty && targets.any((t) => t.mix)
            ? 'Mixes not read yet'
            : _chosenMixes.isEmpty && store.mixes.isNotEmpty
            ? 'Choose a mix'
            : 'Choose channels',
      );
    }
    return Stack(
      fit: StackFit.expand,
      children: [
        if (_shown case final link?)
          _QrCode(link, label: 'Join code for ${store.role.label}')
        else
          _Empty(icon: Icons.qr_code_2, label: store.error ?? 'Making a code'),
        if (store.joinedAt case final at?) _Joined(at, key: ValueKey(at)),
      ],
    );
  }

  /// Whether joining can change what other new devices get.
  bool get _guards =>
      store.access?.guardsNew == true &&
      store.access?.defaultRole == RemoteRole.full;

  /// Whether this computer can also be joined from a browser.
  bool get _web => _browser || store.access == null || store.webReason == null;

  Widget _choices(BuildContext context, {bool tight = false}) {
    final p = ConsolePalette.of(context);
    final targets = store.access?.targets ?? const <RemoteControlTarget>[];
    final musician = store.role == RemoteRole.musician;
    final sources = [
      for (final t in targets)
        if (t.source) t,
    ];
    final mixes = store.mixes;
    Widget big(String label, IconData icon, bool on, VoidCallback onTap) =>
        ConsoleKey(
          width: double.infinity,
          label: label,
          toggle: true,
          on: on,
          outlined: true,
          horizontalPadding: AppDesign.spaceSm,
          height: tight ? AppDesign.touchTarget : _choiceHeight,
          onPressed: onTap,
          glyph: tight
              ? null
              : Column(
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
        );
    Widget note(IconData icon, String text, {bool low = false}) => SizedBox(
      height: low
          ? AppDesign.touchTarget - AppDesign.spaceLg
          : ConsoleSectionRow.heightOf(context),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Icon(icon, size: AppDesign.iconSize, color: p.mutedText),
          Expanded(
            child: ConsoleFitText(
              [text],
              wrap: true,
              textAlign: TextAlign.start,
              style: consoleTextStyle(
                context,
                ConsoleTextRole.body,
                tone: ConsoleTextTone.muted,
              ),
            ),
          ),
        ],
      ),
    );
    final roles = [
      (RemoteRole.readOnly, Icons.visibility_outlined, true),
      (
        RemoteRole.musician,
        Icons.headphones,
        musician || store.access == null || sources.isNotEmpty,
      ),
      // Only the app can be given that.
      (RemoteRole.full, Icons.tune, !_browser),
    ];
    final mix = _mixLabel;
    final chosen = _sources.length;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (_web)
          ConsoleGroup(
            title: 'Opens in',
            children: [
              ConsoleKeys(
                columns: 2,
                fill: true,
                children: [
                  big('App', Icons.phone_android, !_browser, () {
                    setState(() => _browser = false);
                  }),
                  big('Browser', Icons.language, _browser, () {
                    setState(() => _browser = true);
                    if (store.role == RemoteRole.full) {
                      store.choose(RemoteRole.readOnly);
                    }
                  }),
                ],
              ),
            ],
          ),
        ConsoleGroup(
          title: 'Access',
          children: [
            ConsoleKeys(
              columns: roles.where((role) => role.$3).length,
              fill: true,
              children: [
                for (final (role, icon, offered) in roles)
                  if (offered)
                    big(
                      role.label,
                      icon,
                      store.role == role,
                      () => _chooseRole(role),
                    ),
              ],
            ),
            // One row for every role, so nothing moves.
            if (!musician)
              store.role == RemoteRole.full
                  ? note(Icons.edit_outlined, 'Can change everything')
                  : note(Icons.edit_off_outlined, 'Can look, not change')
            else
              Row(
                spacing: AppDesign.spaceSm,
                children: [
                  if (mixes.isNotEmpty)
                    Expanded(
                      flex: 2,
                      child: Builder(
                        builder: (anchor) => ConsoleKey(
                          width: double.infinity,
                          height: ConsoleSectionRow.heightOf(context),
                          label: mix ?? 'Mix',
                          semanticLabel: 'Mix, ${mix ?? 'none'}',
                          icon: Icons.speaker_outlined,
                          trailing: ConsoleEndIcon(
                            Icons.expand_more,
                            color: p.mutedText,
                          ),
                          onPressed: () => _pickMix(anchor, mixes),
                        ),
                      ),
                    ),
                  Expanded(
                    child: Builder(
                      builder: (anchor) => ConsoleKey(
                        width: double.infinity,
                        height: ConsoleSectionRow.heightOf(context),
                        label: '$chosen',
                        semanticLabel: '$chosen channels',
                        icon: Icons.mic_none,
                        trailing: ConsoleEndIcon(
                          widget.onStrips
                              ? Icons.chevron_right
                              : Icons.expand_more,
                          color: p.mutedText,
                        ),
                        unavailableReason: 'No channels on this mixer',
                        onPressed: sources.isEmpty
                            ? null
                            : widget.onStrips
                            ? () => Navigator.pop(
                                context,
                                StripsAsked({
                                  for (final t in sources) t.key,
                                }, _sources),
                              )
                            : () => _pickChannels(anchor),
                      ),
                    ),
                  ),
                ],
              ),
            if (_guards)
              store.protectsNew
                  ? note(
                      Icons.lock_outline,
                      'Other new devices will start view only',
                      low: tight,
                    )
                  : note(
                      Icons.lock_open_outlined,
                      'Other new devices keep full access',
                      low: tight,
                    ),
          ],
        ),
      ],
    );
  }

  Future<void> _chooseRole(RemoteRole role) async {
    if (role == store.role) return;
    if (role == RemoteRole.full) {
      final confirmed = await showConsoleConfirmation(
        context,
        title: 'Make a full access code?',
        message: 'Whoever scans it can change the whole mixer, scenes and recordings.',
        confirmLabel: 'Allow full access',
        danger: true,
      );
      if (!confirmed || !mounted) return;
    }
    store.choose(role);
  }

  Future<void> _pickMix(
    BuildContext anchor,
    List<RemoteControlTarget> mixes,
  ) async {
    final chosen = {for (final mix in _chosenMixes) mix.key};
    final every = chosen.length > 1;
    final key = await showAnchoredMenu<String>(anchor, [
      if (mixes.length > 1)
        CheckedPopupMenuItem(
          value: '',
          checked: every,
          child: const Text('Every mix'),
        ),
      for (final mix in mixes)
        CheckedPopupMenuItem(
          value: mix.key,
          checked: !every && chosen.contains(mix.key),
          child: Text(
            store.labelOf(mix),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (key == null || !mounted) return;
    store.chooseStrips({
      ..._sources,
      for (final mix in mixes)
        if (key.isEmpty || key == mix.key) ...store.mixStrips(mix.key),
    });
  }

  void _pickChannels(BuildContext anchor) => showAnchoredPopover<void>(
    label: 'Channels',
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
        void change(Set<String> next) =>
            store.chooseStrips({...next, ..._chosen(source: false)});

        return SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  AppDesign.spaceMd,
                  AppDesign.spaceXs,
                  AppDesign.spaceSm,
                  0,
                ),
                child: ConsoleGroupTitle(
                  'Channels',
                  end: ConsoleKey(
                    label: all ? 'None' : 'All',
                    onPressed: () => change({
                      if (!all)
                        for (final t in sources) t.key,
                    }),
                  ),
                ),
              ),
              ConsoleChoiceGrid<String>(
                options: [
                  for (final source in sources)
                    (source.key, store.labelOf(source)),
                ],
                isOn: chosen.contains,
                onTap: (key) => change(
                  chosen.contains(key)
                      ? chosen.difference({key})
                      : {...chosen, key},
                ),
              ),
            ],
          ),
        );
      },
    ),
  );
}

/// The bar of the other pages, with a way back.
class _Bar extends StatelessWidget {
  final String title;
  final List<Widget> actions;
  const _Bar(this.title, {this.actions = const []});

  @override
  Widget build(BuildContext context) {
    final compact =
        MediaQuery.sizeOf(context).width < AppDesign.compactToolbarBreakpoint;
    void back() => Navigator.pop(context);
    return MixerBarFrame(
      compact: compact,
      startsWithKey: true,
      onHome: back,
      homeLabel: 'Back',
      readout: Row(
        children: [
          ConsoleIconButton(
            label: 'Back',
            onPressed: back,
            child: const Icon(Icons.arrow_back),
          ),
          Expanded(
            child: ConsoleShrink(
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: mixerType(
                  context,
                  compact
                      ? AppDesign.compactParameterValue
                      : AppDesign.parameterValue,
                  weight: FontWeight.w600,
                ),
              ),
            ),
          ),
        ],
      ),
      actions: actions,
    );
  }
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
    final copy = !store.complete
        ? null
        : browser
        ? store.webLink
        : link?.toString();
    final since = copy == null ? null : store.since;
    final text = browser
        ? store.webAddress
        : link == null
        ? null
        : '${link.name} · ${link.hosts.first}';
    final gone = since == null
        ? 1.0
        : steadyNow().difference(since).inMilliseconds /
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
              const SizedBox(width: AppDesign.spaceMd),
              Expanded(
                child: ConsoleText(
                  text ?? '',
                  role: ConsoleTextRole.body,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              Visibility(
                visible: copy != null,
                maintainState: true,
                maintainAnimation: true,
                maintainSize: true,
                child: ConsoleIconButton(
                  label: 'Copy join link',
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
              const SizedBox(width: AppDesign.spaceMd - AppDesign.keyAir),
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
    return Padding(
      padding: AppDesign.panelPadding,
      child: Column(
        mainAxisSize: MainAxisSize.min,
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
    final left = _shown - steadyNow().difference(at);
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
            color: p.accentFill,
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
    canvas.drawRect(Offset.zero & size, Paint()..color = paper);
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
class _DevicesPage extends StatefulWidget {
  final JoinHostStore store;
  final bool onStrips;

  /// Channels that were just chosen for one of them.
  final StripsAsked? answer;
  const _DevicesPage(this.store, {required this.onStrips, this.answer});

  @override
  State<_DevicesPage> createState() => _DevicesPageState();
}

class _DevicesPageState extends State<_DevicesPage> {
  JoinHostStore get store => widget.store;

  void _ask(StripsAsked asked) => Navigator.pop(context, asked);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _review());
  }

  void _review() {
    final answer = widget.answer, draft = answer?.device, view = store.access;
    final client = view?.clients
        .where((client) => client.id == draft?.client)
        .firstOrNull;
    if (!mounted || draft == null || view == null || client == null) return;
    unawaited(
      RemoteClientAccess.edit(
        context,
        view,
        client,
        onApply: store.applyAccess,
        onAskStrips: widget.onStrips ? _ask : null,
        draft: RemoteAccessDraft(
          draft.client,
          {
            ...answer!.chosen,
            ...draft.strips.difference(answer.from),
          }.intersection({for (final t in view.targets) t.key}),
          draft.mainFaders,
        ),
      ),
    );
  }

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
              const _Bar('Joined devices'),
              Expanded(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(AppDesign.spaceMd),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    spacing: AppDesign.spaceMd,
                    children: [
                      if (store.access case final view?)
                        RemoteClientAccess(
                          view: view,
                          busy: store.busy,
                          onApply: store.applyAccess,
                          onRevoke: store.removeDevice,
                          onAskStrips: widget.onStrips ? _ask : null,
                        ),
                      if (store.error case final error?)
                        ConsoleSections(
                          children: [
                            ConsolePanelNote(
                              error,
                              icon: Icons.warning_amber_rounded,
                              tone: ConsoleTextTone.warning,
                            ),
                          ],
                        ),
                    ],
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
