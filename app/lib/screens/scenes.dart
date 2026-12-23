// Snapshot library plus named show capture and recall.
// Local transactions and guarded provider operations keep separate authorities.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:material_ui/material_ui.dart';

import '../engine.dart' show NativeSnapshotsVm, NativeSnapshotsStatus;
import '../core/scenes_store.dart';
import '../mixer/components/layer_action_review.dart';
import '../widgets/native_library.dart';
import '../ui/console.dart';

String _slotNumber(int number) => number.toString().padLeft(3, '0');

class U4ScenesPage extends StatefulWidget {
  final ScenesStore store;
  final VoidCallback? onOpenSceneFile;

  const U4ScenesPage(
      {super.key, required this.store, this.onOpenSceneFile});

  @override
  State<U4ScenesPage> createState() => _U4ScenesPageState();
}

class _U4ScenesPageState extends State<U4ScenesPage> {
  bool? _localTab;

  Future<void> _confirm({
    required String title,
    required String body,
    required String label,
    required VoidCallback action,
    bool danger = false,
  }) async {
    final store = widget.store;
    if (store.busy || !store.online) return;
    final captured = store.actionContext;
    final ok = await showConsoleConfirmation(context,
        title: title, message: body, confirmLabel: label, danger: danger);
    if (!mounted || !identical(store, widget.store) || ok != true) return;
    if (store.validateActionContext(captured)) action();
  }

  bool get _ready =>
      widget.store.online && !widget.store.busy && !widget.store.nativeBusy;

  Future<String?> _name(String title, String verb,
      {String initial = ''}) async {
    final store = widget.store;
    if (!_ready) return null;
    final captured = store.actionContext;
    final result = await showConsoleNameDialog(context,
        title: title,
        fieldLabel: 'Name',
        initialValue: initial,
        confirmLabel: verb);
    if (!mounted ||
        !identical(store, widget.store) ||
        result == null ||
        result.trim().isEmpty ||
        !store.validateActionContext(captured)) {
      return null;
    }
    return result.trim();
  }

  Future<void> _capture({bool newShow = false}) async {
    final store = widget.store;
    final name = await _name(
        newShow || store.show == null ? 'New show' : 'Capture in ${store.show}',
        'Capture');
    if (name == null || !mounted) return;
    final show = newShow ? name : store.show ?? name;
    void save() {
      if (newShow) store.beginShow();
      store.captureShow(name);
    }

    // Check a new show's name against existing shows before changing the
    // selection. Cancelling the dialog must not select another show.
    if (store.captureWillOverwrite(name, inShow: show)) {
      await _confirm(
          title: 'Replace scene?',
          body: 'Overwrite “$name” in “$show”? This cannot be undone.',
          label: 'Replace',
          danger: true,
          action: save);
      return;
    }
    save();
  }

  Future<void> _chooseShow(BuildContext anchor) async {
    final store = widget.store;
    if (!store.canBrowseShows) return;
    final captured = store.actionContext;
    final shows = List<String>.unmodifiable(store.shows);
    final canCreate = _ready;
    final emptyShow = store.canDeleteEmptyShow ? store.show : null;
    final index = await showAnchoredMenu<int>(anchor, [
      for (var i = 0; i < shows.length; i++)
        PopupMenuItem(
            value: i,
            child: Row(children: [
              Expanded(
                  child: Text(shows[i],
                      maxLines: 1, overflow: TextOverflow.ellipsis)),
              if (store.show == shows[i])
                const Icon(Icons.check, size: 18),
            ])),
      if (canCreate) ...[
        const PopupMenuDivider(),
        const PopupMenuItem(value: -1, child: Text('New show')),
        if (emptyShow != null)
          PopupMenuItem(value: -2, child: Text('Delete empty show',
              style: TextStyle(color: ConsolePalette.of(context).readable(ConsolePalette.of(context).mute)))),
      ],
    ]);
    if (!mounted || index == null || !identical(widget.store, store)) return;
    if (index == -2 && emptyShow != null) {
      if (!store.validateActionContext(captured) ||
          !store.canDeleteEmptyShow || store.show != emptyShow) {
        return;
      }
      await _confirm(
          title: 'Delete empty show?',
          body: 'Remove “$emptyShow” from this library.',
          label: 'Delete',
          danger: true,
          action: () => store.deleteEmptyShow(emptyShow, captured));
    } else if (index == -1) {
      if (!canCreate || !store.validateActionContext(captured)) return;
      await _capture(newShow: true);
    } else if (index >= 0 && index < shows.length) {
      store.selectShow(shows[index], captured);
    }
  }

  Future<void> _actions(BuildContext anchor, String name, Object captured,
      {SceneEntryVm? entry}) async {
    final store = widget.store;
    if (!_ready || !store.validateActionContext(captured)) return;
    final unavailable = store.fullRecallUnavailable;
    final choice = await showAnchoredMenu<String>(anchor, [
      PopupMenuItem(
          enabled: unavailable == null,
          value: 'recall',
          child: Text(unavailable != null
              ? 'Recall · $unavailable'
              : entry == null ? 'Recall scene' : 'Recall snapshot')),
      if (store.selectiveRecallOffered)
        PopupMenuItem(
            enabled: store.canRecall,
            value: 'inputs',
            child: const Text('Selective recall…')),
      if (entry == null &&
          store.showOrderSupported &&
          store.showScenes.length > 1)
        const PopupMenuItem(value: 'move', child: Text('Move…')),
      if (entry != null)
        const PopupMenuItem(value: 'rename', child: Text('Rename')),
      PopupMenuItem(
          value: 'delete',
          child: Text('Delete',
              style: TextStyle(color: ConsolePalette.of(context).readable(ConsolePalette.of(context).mute)))),
    ]);
    if (!mounted ||
        choice == null ||
        !identical(store, widget.store) ||
        !store.validateActionContext(captured)) {
      return;
    }
    final target = entry == null
        ? '“$name” in “${store.show}”'
        : '${_slotNumber(entry.number)} · $name';
    switch (choice) {
      case 'inputs':
        await showSelectiveRecall(
          context,
          scene: entry == null && store.show == name ? name : target,
          load: () => store.sceneControls(name, captured, number: entry?.number),
          visible: () => mounted && identical(widget.store, store),
        );
      case 'recall':
        await _confirm(
            title: recallTitle(target),
            body: recallDetail,
            label: recallLabel,
            action: () => entry == null
                ? store.recallShow(name)
                : store.recall(entry.number));
      case 'move':
        if (entry != null || !anchor.mounted) return;
        final order = List<String>.unmodifiable(store.showScenes);
        final from = order.indexOf(name);
        if (from < 0) return;
        final to = await showAnchoredPopover<int>(
            anchor, (_) => _ScenePositionPicker(order: order, from: from));
        if (mounted && identical(widget.store, store) && to != null) {
          store.moveScene(name, to, captured);
        }
      case 'rename':
        if (entry == null) return;
        final slot = _slotNumber(entry.number);
        final text = await _name('Rename snapshot $slot', 'Rename', initial: name);
        if (text != null && text != name) store.rename(entry.number, text);
      case 'delete':
        await _confirm(
            title: 'Delete $target?',
            body: 'This cannot be undone.',
            label: 'Delete',
            danger: true,
            action: () => entry == null
                ? store.deleteShow(name)
                : store.remove(entry.number));
    }
  }

  Future<void> _clear() async {
    final count = widget.store.entries.length;
    if (count == 0) return;
    await _confirm(
        title: count == 1
            ? 'Delete 1 local snapshot?'
            : 'Delete all $count local snapshots?',
        body: 'Shows are kept. This cannot be undone.',
        label: count == 1 ? 'Delete' : 'Delete all',
        danger: true,
        action: widget.store.clearAll);
  }

  Widget _row(BuildContext context, String name, Object captured,
      {SceneEntryVm? entry, int? position}) {
    final palette = ConsolePalette.of(context);
    final active = entry?.current == true;
    return Builder(
        builder: (anchor) => Semantics(
          button: _ready,
          enabled: _ready,
          child: InkWell(
            onTap: _ready
                ? () => _actions(anchor, name, captured, entry: entry)
                : null,
            borderRadius: AppDesign.radius,
            child: Container(
                constraints: const BoxConstraints(minHeight: 50),
                padding: const EdgeInsets.symmetric(horizontal: 12),
                decoration: BoxDecoration(
                    color: active ? palette.selected : palette.panel,
                    borderRadius: AppDesign.radius),
                child: Row(children: [
                  if (entry != null)
                    Text(_slotNumber(entry.number),
                        style: TextStyle(
                            color: active ? palette.accent : palette.mutedText))
                  else if (position != null)
                    Text(position.toString().padLeft(2, '0'),
                        style: TextStyle(color: palette.mutedText))
                  else
                    Icon(Icons.layers_outlined, size: 19, color: palette.mutedText),
                  const SizedBox(width: 12),
                  Expanded(
                      child: Text(name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: AppDesign.text(
                              color: palette.text,
                              weight: FontWeight.w500))),
                  if (active)
                    Icon(Icons.check,
                        color: palette.accent,
                        semanticLabel: 'Current snapshot',
                        size: 19),
                  if (widget.store.showLibraryActions) ...[
                    const SizedBox(width: 10),
                    Icon(Icons.more_horiz, color: palette.mutedText, size: 21),
                  ],
                ])))));
  }

  Widget _shows(BuildContext context, {required bool compact}) {
    final store = widget.store;
    final shows = store.shows;
    final choose = store.canBrowseShows && (_ready || shows.length > 1);
    final scenes = store.showScenes;
    final ordered = store.showOrderSupported;
    final captured = store.actionContext;
    return _list(
      id: ('shows', store.show),
      count: scenes.length,
      item: (index) => _row(context, scenes[index], captured,
          position: ordered ? index + 1 : null),
      header: Row(children: [
        if (!compact) ...[
          const _SectionTitle('Shows'),
          const SizedBox(width: 12),
        ],
        Expanded(
            child: shows.isEmpty
                ? Text('No shows',
                    style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: ConsolePalette.of(context).mutedText))
                : Builder(
                    builder: (anchor) => Semantics(
                      button: choose,
                      enabled: choose,
                      label: 'Show',
                      child: InkWell(
                        onTap: choose ? () => _chooseShow(anchor) : null,
                        child: SizedBox(
                            height: 48,
                            child: Row(children: [
                              Flexible(
                                  child: Text(store.show ?? 'Choose show',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(color: choose
                                          ? ConsolePalette.of(context).accent
                                          : ConsolePalette.of(context).text))),
                              if (choose) const Icon(Icons.expand_more, size: 18),
                            ])))))),
        if (widget.onOpenSceneFile != null)
          ConsoleIconButton(label: 'Open scene or preset', onPressed: store.busy ? null : widget.onOpenSceneFile, child: const Icon(Icons.folder_open_outlined, size: 21)),
        if (store.showLibraryActions)
          ConsoleIconButton(label: store.show == null ? 'New show' : 'Capture scene', onPressed: _ready ? () => _capture() : null, child: const Icon(Icons.add)),
      ]),
    );
  }

  Widget _snapshots(BuildContext context, {required bool compact}) {
    final store = widget.store;
    final entries = store.entries;
    final captured = store.actionContext;
    Future<void> save() async {
      final name = await _name('Save local snapshot', 'Save');
      if (name != null) store.save(name);
    }

    return _list(
      id: 'snapshots',
      count: entries.length,
      item: (index) =>
          _row(context, entries[index].name, captured, entry: entries[index]),
      header: Row(children: [
        if (!compact)
          const Expanded(child: _SectionTitle('Local snapshots'))
        else if (store.showLibraryActions)
          Expanded(child: Align(
              alignment: Alignment.centerLeft,
              child: ConsoleButton(
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: _ready ? save : null,
                  icon: Icons.add,
                  label: 'Save snapshot')))
        else if (entries.isEmpty)
          Expanded(child: Text('No local snapshots',
              style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: ConsolePalette.of(context).mutedText))),
        if (store.showLibraryActions && entries.isNotEmpty)
          Builder(
              builder: (anchor) => ConsoleIconButton(label: 'Manage snapshots', onPressed: !_ready
                      ? null
                      : () async {
                          final captured = store.actionContext;
                          final clear = await showAnchoredMenu<bool>(anchor, [
                            PopupMenuItem(
                                value: true,
                                child: Text('Delete all',
                                    style: TextStyle(
                                        color:
                                            ConsolePalette.of(anchor).readable(ConsolePalette.of(anchor).mute)))),
                          ]);
                          if (mounted &&
                              clear == true &&
                              identical(store, widget.store) &&
                              store.validateActionContext(captured)) {
                            await _clear();
                          }
                        }, child: const Icon(Icons.more_horiz))),
        if (store.showLibraryActions && !compact)
          ConsoleIconButton(label: 'Save snapshot', onPressed: _ready ? save : null, child: const Icon(Icons.add)),
      ]),
    );
  }

  // Capture the library revision alongside the list. A delayed builder
  // must never pair an old item with a newer recall authorization.
  Widget _list({
    required Object id,
    required Widget header,
    required int count,
    required Widget Function(int index) item,
  }) => ListView.builder(
      key: PageStorageKey((widget.store, id)),
      primary: false,
      padding: EdgeInsets.zero,
      itemCount: count + 1,
      itemBuilder: (context, index) => index == 0
          ? header
          : Padding(
              padding: const EdgeInsets.only(bottom: AppDesign.spaceXs),
              child: item(index - 1)));

  Widget _libraries(BuildContext context) => LayoutBuilder(
      builder: (context, box) {
        if (box.maxWidth >= AppDesign.phoneBreakpoint) {
          return Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Expanded(child: _shows(context, compact: false)),
            const SizedBox(width: AppDesign.spaceLg),
            Expanded(child: _snapshots(context, compact: false)),
          ]);
        }
        final palette = ConsolePalette.of(context);
        final snapshots = _localTab ??
            (widget.store.shows.isEmpty && widget.store.entries.isNotEmpty);
        Widget tab(bool local, String label) {
          final selected = snapshots == local;
          return Expanded(
              child: Semantics(
                  selected: selected,
                  child: ConsoleButton(
                      label: label,
                      variant: ConsoleButtonVariant.quiet,
                      selected: selected,
                      padding: ConsoleButtonPadding.tight,
                      onPressed: () => setState(() => _localTab = local))));
        }
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          DecoratedBox(
              decoration: BoxDecoration(
                  color: palette.well, borderRadius: AppDesign.radius),
              child: Row(children: [
                tab(false, 'Shows'),
                tab(true, 'Local snapshots'),
              ])),
          Expanded(child: snapshots
              ? _snapshots(context, compact: true)
              : _shows(context, compact: true)),
        ]);
      });

  Widget _mixer(BuildContext context) {
    final store = widget.store;
    final status = store.status;
    final description = store.libraryDescription;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      NativeLibrarySection(store: store),
      if (store.nativeSnapshots.supported) ...[
        const SizedBox(height: AppDesign.spaceSm),
        _NativeSnapshotsSection(view: store.nativeSnapshots),
      ],
      const SizedBox(height: AppDesign.spaceXs),
      ConsoleBusyBar(
          busy: store.busy &&
              !store.nativeBusy &&
              store.recallNotice?.pending != true),
      const SizedBox(height: AppDesign.spaceXs),
      // The outcome comes first, then what the library can do.
      ConsoleStatusLine(
          (store.busy ? null : status?.replaceAll('\n', ' ')) ?? description,
          tone: store.busy || status == null ? ConsoleTextTone.muted : ConsoleTextTone.normal),
    ]);
  }

  @override
  Widget build(BuildContext context) => Scaffold(
      resizeToAvoidBottomInset: false,
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
          child: ListenableBuilder(
              listenable: widget.store,
              builder: (context, _) => Center(
                  child: ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 1080),
                      child: Padding(
                          padding: AppDesign.pagePadding,
                          child: LayoutBuilder(builder: (context, box) {
                            // Keep the mixer accessible above long shows.
                            // Large status reports scroll within their own area.
                            return Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  ConstrainedBox(
                                      constraints: BoxConstraints(
                                          maxHeight: box.maxHeight * .4),
                                      child: ConsoleMoreBelow(
                                          surface: ConsolePalette.of(context).page,
                                          child: SingleChildScrollView(
                                              primary: false,
                                              child: _mixer(context)))),
                                  if (box.maxHeight >= 150)
                                    const SizedBox(height: AppDesign.spaceMd),
                                  Expanded(child: _libraries(context)),
                                ]);
                          })))))));
}

/// Full recall can outlive its page. The shell keeps Stop and any uncertain
/// result visible even while the operator returns to the mixer.
class SceneRecallBar extends StatelessWidget {
  const SceneRecallBar({super.key, required this.store, required this.showSuccess});

  final ScenesStore store;
  final bool showSuccess;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final notice = store.recallNotice;
        if (notice == null || (!notice.pending && !notice.warning && !showSuccess)) {
          return const SizedBox.shrink();
        }
        final p = ConsolePalette.of(context);
        final text = SingleChildScrollView(
            key: ValueKey(notice.text),
            primary: false,
            padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
            child: Semantics(
                liveRegion: true,
                child: Text(notice.text, style: TextStyle(color: p.text))));
        Widget action({bool narrow = false}) => notice.pending
            ? ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                onPressed: store.canStopRecall ? store.stopRecall : null,
                icon: narrow ? null : Icons.stop,
                label: 'Stop recall')
            : ConsoleIconButton(
                label: 'Dismiss recall result',
                onPressed: store.dismissRecallNotice,
                child: const Icon(Icons.close));
        return ColoredBox(
            color: notice.warning
                ? Color.alphaBlend(p.amber.withValues(alpha: .16), p.panel)
                : p.panel,
            child: Column(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
              Flexible(child: LayoutBuilder(builder: (context, box) {
                // In the sidebar of a phone on its side.
                if (box.maxWidth < AppDesign.touchTarget * 5) {
                  return Column(children: [
                    Expanded(
                        child: Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: AppDesign.spaceXs),
                            child: text)),
                    action(narrow: true),
                  ]);
                }
                return Row(children: [
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: ConstrainedBox(
                          constraints: BoxConstraints(
                              maxHeight: MediaQuery.sizeOf(context).height * .2),
                          child: text)),
                  action(),
                ]);
              })),
              if (notice.pending) const LinearProgressIndicator(minHeight: 2),
            ]));
      });
}

class _ScenePositionPicker extends StatefulWidget {
  final List<String> order;
  final int from;
  const _ScenePositionPicker({required this.order, required this.from});

  @override
  State<_ScenePositionPicker> createState() => _ScenePositionPickerState();
}

class _ScenePositionPickerState extends State<_ScenePositionPicker> {
  static const _height = 48.0;
  ScrollController? _scroll;

  @override
  void dispose() {
    _scroll?.dispose();
    super.dispose();
  }

  Widget _position(BuildContext context, int index) {
    final palette = ConsolePalette.of(context);
    final current = index == widget.from;
    final name = widget.order[index];
    final label = current
        ? name
        : index < widget.from
            ? 'Before $name'
            : 'After $name';
    return Semantics(
        selected: current,
        button: !current,
        child: InkWell(
            onTap: current ? null : () => Navigator.pop(context, index),
            child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
                child: Row(children: [
                  Text((index + 1).toString().padLeft(2, '0'),
                      style: TextStyle(color: palette.mutedText)),
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: Text(label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                              color: current ? palette.accent : palette.text))),
                  if (current)
                    Icon(Icons.check, size: 18, color: palette.accent),
                ]))));
  }

  @override
  Widget build(BuildContext context) {
    final count = widget.order.length;
    return ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 7 * _height),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Padding(
              padding: AppDesign.panelPadding,
              child: Text('Move “${widget.order[widget.from]}”',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.text(
                      color: ConsolePalette.of(context).text,
                      weight: FontWeight.w600))),
          Flexible(child: LayoutBuilder(builder: (context, box) {
            final visible = (box.maxHeight / _height).floor().clamp(1, count);
            final start = (widget.from - visible ~/ 2).clamp(0, count - visible);
            _scroll ??= ScrollController(initialScrollOffset: start * _height);
            return ListView.builder(
                controller: _scroll,
                shrinkWrap: true,
                padding: EdgeInsets.zero,
                itemExtent: _height,
                itemCount: count,
                itemBuilder: _position);
          })),
        ]));
  }
}

class _NativeSnapshotsSection extends StatelessWidget {
  final NativeSnapshotsVm view;

  const _NativeSnapshotsSection({required this.view});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final message = switch (view.status) {
      NativeSnapshotsStatus.unknown => 'Snapshot support not reported',
      NativeSnapshotsStatus.unsupported => view.driver == 'sim'
          ? 'Unavailable in simulator'
          : 'Snapshot reports unsupported',
      NativeSnapshotsStatus.unavailable => 'Unavailable while disconnected',
      NativeSnapshotsStatus.loading => 'Loading mixer snapshots…',
      NativeSnapshotsStatus.ready =>
        view.complete ? 'Stored mixer snapshots' : 'Observed slots (partial)',
    };
    String? reportedName;
    for (final slot in view.slots) {
      if (slot.slot == view.current && slot.name.trim().isNotEmpty) {
        reportedName = slot.name;
      }
    }
    return Container(
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      decoration: BoxDecoration(
          color: palette.well,
          border: Border.all(color: palette.railBorder),
          borderRadius: AppDesign.radius),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const _SectionTitle('Mixer snapshots'),
          Text(view.error ?? message,
              style: AppDesign.text(size: AppDesign.caption, color: palette.mutedText)),
          if (view.status == NativeSnapshotsStatus.ready) ...[
            const SizedBox(height: AppDesign.spaceSm),
            Text(
                view.current == null
                    ? 'No native recall slot reported.'
                    : 'Last reported slot ${view.current}'
                        '${reportedName == null ? '' : ', $reportedName'}',
                style: AppDesign.text(
                    size: AppDesign.smallLabel,
                    weight: FontWeight.w600,
                    color: palette.text)),
            const SizedBox(height: AppDesign.spaceSm),
            if (view.slots.isEmpty)
              Text('No slot names reported yet.',
                  style: AppDesign.text(size: AppDesign.caption, color: palette.mutedText)),
            for (final slot in view.slots)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 6),
                child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('Slot ${slot.slot}',
                          style: AppDesign.text(size: AppDesign.caption, color: palette.textSecondary)),
                      const SizedBox(width: AppDesign.spaceMd),
                      Expanded(
                        child: Text(
                            slot.name.trim().isEmpty
                                ? 'Name not reported'
                                : slot.name,
                            style:
                                AppDesign.text(size: AppDesign.smallLabel, color: palette.text)),
                      ),
                    ]),
              ),
          ],
        ],
      ),
    );
  }
}

class _SectionTitle extends StatelessWidget {
  final String text;
  const _SectionTitle(this.text);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Text(text,
          style: AppDesign.text(
              size: AppDesign.caption,
              weight: FontWeight.w700,
              color: ConsolePalette.of(context).textSecondary)),
    );
  }
}
