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

  /// Runs before a snapshot step, which can change what is under a finger.
  final VoidCallback onSteps;

  const U4ScenesPage(
      {super.key,
      required this.store,
      required this.onSteps,
      this.onOpenSceneFile});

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
                  child: ConsoleShrink(child: Text(shows[i],
                      maxLines: 1, overflow: TextOverflow.ellipsis))),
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
      if (store.canRecall)
        PopupMenuItem(
          enabled: unavailable == null,
          value: 'recall',
          child: Text(unavailable != null
              ? 'Recall · $unavailable'
              : entry == null ? 'Recall scene' : 'Recall snapshot')),
      if (store.selectiveRecallOffered && store.canRecall)
        const PopupMenuItem(
            value: 'inputs', child: Text('Selective recall…')),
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
            child: Ink(
                height: ConsoleSectionRow.heightOf(context),
                padding:
                    const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
                color: active ? palette.selected : null,
                child: Row(children: [
                  if (entry != null)
                    Text(_slotNumber(entry.number),
                        style: TextStyle(
                            color: active ? palette.accent : palette.mutedText))
                  else if (position != null)
                    Text(position.toString().padLeft(2, '0'),
                        style: TextStyle(color: palette.mutedText))
                  else
                    Icon(Icons.layers_outlined,
                        size: AppDesign.iconSize, color: palette.mutedText),
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                      child: ConsoleShrink(child: Text(name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: AppDesign.text(
                              color: palette.text,
                              weight: FontWeight.w500)))),
                  if (active)
                    Icon(Icons.check,
                        color: palette.accent,
                        semanticLabel: 'Current snapshot',
                        size: AppDesign.iconSize),
                  if (widget.store.showLibraryActions) ...[
                    const SizedBox(width: AppDesign.spaceSm),
                    Icon(Icons.more_horiz,
                        color: palette.mutedText, size: AppDesign.iconSize),
                  ],
                ])))));
  }

  /// Something of the library itself, at the end of its first row.
  static Widget _headerKey(String label, IconData icon, VoidCallback? run) =>
      SizedBox(
          width: AppDesign.touchTarget,
          child: ConsoleIconButton(
              label: label,
              onPressed: run,
              child: Icon(icon, size: AppDesign.iconSize)));

  Widget _shows(BuildContext context, {Widget? tabs}) {
    final compact = tabs != null;
    final store = widget.store;
    final shows = store.shows;
    final choose = store.canBrowseShows && (_ready || shows.length > 1);
    final scenes = store.showScenes;
    final ordered = store.showOrderSupported;
    final captured = store.actionContext;
    return _list(
      tabs: tabs,
      id: ('shows', store.show),
      count: scenes.length,
      item: (index) => _row(context, scenes[index], captured,
          position: ordered ? index + 1 : null),
      header: ConsoleSectionRow(children: [
        Expanded(
            child: Row(children: [
          const SizedBox(width: AppDesign.spaceMd),
          if (!compact) ...[
            const _SectionTitle('Shows'),
            const SizedBox(width: AppDesign.spaceMd),
          ],
          Expanded(
            child: shows.isEmpty
                ? const ConsoleText('No shows', tone: ConsoleTextTone.muted)
                : Builder(
                    builder: (anchor) => Semantics(
                      button: choose,
                      enabled: choose,
                      label: 'Show',
                      child: InkWell(
                        onTap: choose ? () => _chooseShow(anchor) : null,
                        child: SizedBox(
                            height: ConsoleSectionRow.heightOf(context),
                            child: Row(children: [
                              Flexible(
                                  child: ConsoleShrink(child: Text(store.show ?? 'Choose show',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: AppDesign.text(
                                          color: ConsolePalette.of(context).text,
                                          weight: FontWeight.w600)))),
                              if (choose)
                                const Icon(Icons.arrow_drop_down,
                                    size: AppDesign.iconSize),
                            ])))))),
        ])),
        if (widget.onOpenSceneFile != null)
          _headerKey('Open scene or preset', Icons.folder_open_outlined,
              store.busy ? null : widget.onOpenSceneFile),
        if (store.showLibraryActions)
          _headerKey(store.show == null ? 'New show' : 'Capture scene',
              Icons.add, _ready ? () => _capture() : null),
      ]),
    );
  }

  Widget _snapshots(BuildContext context, {Widget? tabs}) {
    final compact = tabs != null;
    final store = widget.store;
    final entries = store.entries;
    final captured = store.actionContext;
    Future<void> save() async {
      final name = await _name('Save local snapshot', 'Save');
      if (name != null) store.save(name);
    }

    return _list(
      tabs: tabs,
      id: 'snapshots',
      count: entries.length,
      item: (index) =>
          _row(context, entries[index].name, captured, entry: entries[index]),
      header: ConsoleSectionRow(children: [
        if (compact && store.showLibraryActions)
          Expanded(
              child: ConsoleKey(
                  section: true,
                  onPressed: _ready ? save : null,
                  icon: Icons.add,
                  label: 'Save snapshot'))
        else
          Expanded(
              child: Padding(
                  padding: const EdgeInsets.only(left: AppDesign.spaceMd),
                  child: Align(
                      alignment: Alignment.centerLeft,
                      child: !compact
                          ? const _SectionTitle('Local snapshots')
                          : ConsoleText(
                              entries.isEmpty
                                  ? 'No local snapshots'
                                  : entries.length == 1
                                      ? '1 snapshot'
                                      : '${entries.length} snapshots',
                              tone: ConsoleTextTone.muted)))),
        if (store.showLibraryActions && entries.isNotEmpty)
          Builder(
              builder: (anchor) => _headerKey('Manage snapshots', Icons.more_horiz, !_ready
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
                        })),
        if (store.showLibraryActions && !compact)
          _headerKey('Save snapshot', Icons.add, _ready ? save : null),
      ]),
    );
  }

  // Capture the library revision alongside the list. A delayed builder
  // must never pair an old item with a newer recall authorization.
  Widget _list({
    required Widget? tabs,
    required Object id,
    required Widget header,
    required int count,
    required Widget Function(int index) item,
  }) => Align(
      alignment: Alignment.topCenter,
      child: ConsoleSections(children: [
        ?tabs,
        // As tall as its rows, up to the height of the page.
        Flexible(
            child: ListView.separated(
                key: PageStorageKey((widget.store, id)),
                primary: false,
                shrinkWrap: true,
                padding: EdgeInsets.zero,
                itemCount: count + 1,
                separatorBuilder: (context, _) => ColoredBox(
                    color: ConsolePalette.of(context).line,
                    child: const SizedBox(height: 1)),
                itemBuilder: (context, index) =>
                    index == 0 ? header : item(index - 1))),
      ]));

  Widget _libraries(BuildContext context) => LayoutBuilder(
      builder: (context, box) {
        if (box.maxWidth >= AppDesign.phoneBreakpoint) {
          return Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Expanded(child: _shows(context)),
            const SizedBox(width: AppDesign.spaceMd),
            Expanded(child: _snapshots(context)),
          ]);
        }
        final snapshots = _localTab ??
            (widget.store.shows.isEmpty && widget.store.entries.isNotEmpty);
        final tabs = ConsoleTabStrip<bool>(
            tabs: const [(false, 'Shows'), (true, 'Local snapshots')],
            selected: snapshots,
            onSelected: (local) => setState(() => _localTab = local));
        return snapshots
            ? _snapshots(context, tabs: tabs)
            : _shows(context, tabs: tabs);
      });

  Widget _mixer(BuildContext context) {
    final store = widget.store;
    final status = store.status;
    final description = store.libraryDescription;
    final steps = snapshotStepShortcut(context, store, widget.onSteps);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      NativeLibrarySection(store: store),
      if (steps != null) ...[
        const SizedBox(height: AppDesign.spaceSm),
        ConsoleSections(children: [
          ConsoleKey(
              label: 'Snapshot steps',
              icon: Icons.view_carousel_outlined,
              section: true,
              width: double.infinity,
              // Keeps the name at the left.
              trailing: const ConsoleEndIcon(Icons.chevron_right),
              onPressed: steps),
        ]),
      ],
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
      Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
          child: ConsoleStatusLine(
              (store.busy ? null : status?.replaceAll('\n', ' ')) ?? description,
              tone: store.busy || status == null
                  ? ConsoleTextTone.muted
                  : ConsoleTextTone.normal)),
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
                          padding: const EdgeInsets.all(AppDesign.spaceMd),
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
                      child: ConsoleShrink(child: Text(label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                              color: current ? palette.accent : palette.text)))),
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
              child: ConsoleShrink(child: Text('Move “${widget.order[widget.from]}”',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.text(
                      color: ConsolePalette.of(context).text,
                      weight: FontWeight.w600)))),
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
        view.complete ? null : 'Observed slots (partial)',
    };
    final ready = view.status == NativeSnapshotsStatus.ready;
    final current = view.current;
    Widget line(String text) => Padding(
        padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd, vertical: AppDesign.spaceSm),
        child: Text(text,
            style: AppDesign.text(
                size: AppDesign.caption, color: palette.mutedText)));
    return ConsoleSections(children: [
      if (view.error ?? message case final text?) line(text),
      if (ready) ...[
        if (view.slots.isEmpty) line('No slot names reported yet.'),
        if (current != null && !view.slots.any((slot) => slot.slot == current))
          line('Last reported slot $current'),
        for (final slot in view.slots)
          SizedBox(
              height: ConsoleSectionRow.heightOf(context),
              child: Row(children: [
                const SizedBox(width: AppDesign.spaceMd),
                SizedBox(
                    width: AppDesign.space2xl,
                    child: Text('${slot.slot}',
                        style: TextStyle(color: palette.mutedText))),
                Expanded(
                    child: ConsoleShrink(child: Text(
                        slot.name.trim().isEmpty
                            ? 'Name not reported'
                            : slot.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: palette.text)))),
                if (slot.slot == current)
                  Icon(Icons.check,
                      color: palette.accent,
                      semanticLabel: 'Last reported slot',
                      size: AppDesign.iconSize),
                const SizedBox(width: AppDesign.spaceMd),
              ])),
      ],
    ]);
  }
}

class _SectionTitle extends StatelessWidget {
  final String text;
  const _SectionTitle(this.text);

  @override
  Widget build(BuildContext context) {
    return Text(text,
        style: AppDesign.text(
            size: AppDesign.caption,
            weight: FontWeight.w700,
            color: ConsolePalette.of(context).textSecondary));
  }
}
