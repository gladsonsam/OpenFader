part of 'own_page.dart';

/// Below this a strip has no room for its keys and enough travel.
const _shortStrip = AppDesign.touchTarget * 5;

/// Below this a level gives the room of its labels to its travel.
const _shortLevel = AppDesign.touchTarget * 4;

/// One piece as it is on the mixer. [plain] only shows it, for an edit.
class _PieceView extends StatelessWidget {
  final OwnPageState page;
  final PagePiece tile;
  final bool plain;
  const _PieceView({
    required this.page,
    required this.tile,
    required this.plain,
  });

  @override
  Widget build(BuildContext context) {
    final controller = page.controller;
    final channel = tile.strip == null
        ? null
        : controller.pieceStrip(tile.strip!);
    final view = switch ((tile.control, channel)) {
      (PieceKind.strip, final channel?) => LayoutBuilder(
        builder: (context, box) => box.maxHeight < _shortStrip
            ? Padding(
                padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
                child: _FaderPiece(page, tile, channel),
              )
            : page.widget.strip(channel, plain: plain),
      ),
      (PieceKind.fader, final channel?) => _FaderPiece(page, tile, channel),
      (PieceKind.meter, final channel?) => _NamedPiece(
        page,
        channel,
        onTap: () => controller.select(channel),
        label: 'Select ${channel.name}',
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: Center(
            child: SizedBox(
              width: AppDesign.space2xl,
              height: double.infinity,
              child: MixerMeter(
                level: channel.meter,
                stereo: controller.linkedMembers(channel).length > 1,
              ),
            ),
          ),
        ),
      ),
      (PieceKind.eq, final channel?) => _NamedPiece(
        page,
        channel,
        child: MixerEqPreview(
          channel: channel,
          controller: controller,
          phantomLabelSize: AppDesign.microText,
          onOpen: () => page.widget.open(channel, ChannelTab.eq),
        ),
      ),
      (PieceKind.group, _) => GroupPiece(controller: controller, tile: tile),
      (PieceKind.meters, _) => LayoutBuilder(
        builder: (context, box) => ClipRRect(
          borderRadius: AppDesign.radius,
          child: MeterBar(controller: controller, tall: box.maxHeight),
        ),
      ),
      (PieceKind.button, _) => LayoutBuilder(
        builder: (context, box) => CustomButtonKey(
          key: ValueKey(tile.button!.id),
          controller: controller,
          button: tile.button!,
          height: box.maxHeight,
          fit: page.fitOf(tile),
          onEdit: plain ? (_) {} : null,
          onHold: plain ? null : () => page.edit.beginAtPiece(tile),
        ),
      ),
      (final control, _) when control.ofMix => MixPiece(
        controller: controller,
        tile: tile,
        guard: page._guard,
        fit: page.fitOf(tile),
      ),
      _ => const SizedBox.shrink(),
    };
    // Strips have a divider of their own.
    return tile.control == PieceKind.strip
        ? view
        : Padding(
            padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
            child: view,
          );
  }
}

/// A level with the name of its channel, and nothing else.
class _FaderPiece extends StatelessWidget {
  final OwnPageState page;
  final PagePiece tile;
  final MixerChannel channel;
  const _FaderPiece(this.page, this.tile, this.channel);

  @override
  Widget build(BuildContext context) {
    final controller = page.controller;
    final at = channel.channel ?? -1;
    void hold() => controller.edit.beginAtPiece(tile);
    return LayoutBuilder(
      builder: (context, box) => PieceFace(
        // The fader itself shows the selection.
        child: _column(controller, at, hold, box.maxHeight < _shortLevel),
      ),
    );
  }

  Widget _column(
    MixerController controller,
    int at,
    VoidCallback hold,
    bool short,
  ) => Column(
    children: [
      Expanded(
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: RepaintBoundary(
            child: ValueListenableBuilder<int>(
              valueListenable: controller.store.controlReadyNote(at),
              builder: (context, ready, _) => LayoutBuilder(
                builder: (context, box) {
                  final compact = box.maxWidth < AppDesign.touchTarget * 3;
                  if (controller.gainOnFaders && !channel.master) {
                    return GainFaderCell.applies(controller, channel)
                        ? GainFaderCell(
                            channel: channel,
                            controller: controller,
                            compact: compact,
                            markPhantom: true,
                          )
                        : const SizedBox.expand();
                  }
                  return MixerFaderCell(
                    channel: channel,
                    controller: controller,
                    ready: ready,
                    compact: compact,
                    onControlFocus: (control) =>
                        controller.focusReadout(channel, control),
                  );
                },
              ),
            ),
          ),
        ),
      ),
      if (short)
        HoldToEdit(
          controller: controller,
          onEdit: hold,
          child: SizedBox(
            height: AppDesign.spaceXl,
            child: _PieceName(
              controller: controller,
              channel: channel,
              height: AppDesign.spaceXl,
            ),
          ),
        )
      else
        SizedBox(
          height: AppDesign.touchTarget,
          child: _PieceName(
            controller: controller,
            channel: channel,
            height: AppDesign.touchTarget,
            onOpen: () => page.widget.open(channel, null),
            onEdit: hold,
          ),
        ),
    ],
  );
}

/// Something to look at, with the name of its channel below.
class _NamedPiece extends StatelessWidget {
  final OwnPageState page;
  final MixerChannel channel;
  final String? label;
  final VoidCallback? onTap;
  final Widget child;
  const _NamedPiece(
    this.page,
    this.channel, {
    this.label,
    this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final body = PieceFace(
      selected: channel.selected,
      child: Column(
        children: [
          Expanded(
            child: SizedBox(width: double.infinity, child: child),
          ),
          SizedBox(
            height: AppDesign.spaceXl,
            child: _PieceName(
              controller: page.controller,
              channel: channel,
              height: AppDesign.spaceXl,
            ),
          ),
        ],
      ),
    );
    return onTap == null
        ? body
        : Semantics(
            button: true,
            label: label,
            excludeSemantics: true,
            onTap: onTap,
            child: ConsoleFocus(
              onTap: onTap,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: onTap,
                child: body,
              ),
            ),
          );
  }
}

/// The name of a channel below something that is not a whole strip. Without
/// [onOpen] it is only shown.
class _PieceName extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  final double height;
  final VoidCallback? onOpen, onEdit;
  const _PieceName({
    required this.controller,
    required this.channel,
    required this.height,
    this.onOpen,
    this.onEdit,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final gestures = PrefsService.instance.nameGestures;
      final at = channel.channel ?? -1;
      int ready() => controller.store.controlReadyNote(at).value;
      return MixerNameplate(
        // A gesture never ends on the channel of another page.
        key: ValueKey(controller.stripLayer),
        channel: channel,
        showArtwork: false,
        showNumber: false,
        iconHeight: 0,
        nameHeight: height,
        nameOffset: 0,
        nameInset: AppDesign.spaceXs,
        fontSize: AppDesign.controlLabel,
        compact: box.maxWidth < AppDesign.touchTarget * 3,
        readOnly: onOpen == null,
        onSelect: () => controller.select(channel),
        onOpen: onOpen ?? () {},
        // It has no icon to change, so holding it edits the piece.
        gestures: gestures.hold == NameAction.icon
            ? (
                tap: gestures.tap,
                doubleTap: gestures.doubleTap,
                hold: NameAction.layout,
              )
            : gestures,
        onEditLayout: () {
          if (controller.canHoldToEdit) onEdit?.call();
        },
        onChoose: () => controller.choice.start(channel.key),
        onMute: () => toggleStripMute(context, controller, channel, ready()),
        onSolo: () => toggleStripSolo(context, controller, channel, ready()),
      );
    },
  );
}
