part of 'own_page.dart';

/// The kinds of piece that show a channel.
const channelPieces = [
  MusicianControl.strip,
  MusicianControl.fader,
  MusicianControl.meter,
  MusicianControl.eq,
];

/// The keys beside the chosen piece, and what they open.
extension OwnPageTools on OwnPageState {
  /// What the chosen piece can become, beside it. Other pieces stay in reach.
  Widget _tools(MusicianTile tile) {
    final strip = tile.strip == null
        ? null
        : controller.pieceStrip(tile.strip!);
    final changes =
        strip != null &&
        tile.control != MusicianControl.mute &&
        tile.control != MusicianControl.shortcut;
    // A fader of one mix is still a fader.
    final now = tile.control == MusicianControl.level
        ? MusicianControl.fader
        : tile.control;
    final kinds = [
      if (changes)
        for (final kind in channelPieces)
          if (controller.hasPiece(
            MusicianTile(
              control: kind,
              strip: tile.strip,
              x: 0,
              y: 0,
              width: 0,
              height: 0,
            ),
          ))
            kind,
    ];
    final mixes = now == MusicianControl.fader && strip != null
        ? pieceMixes(controller, tile.strip!)
        : const <String, String>{};
    Widget tool(
      String label,
      Widget icon,
      void Function(BuildContext anchor) action, {
      bool selected = false,
    }) => Builder(
      builder: (anchor) => ConsoleIconButton(
        label: label,
        selected: selected,
        onPressed: () {
          if (edit.active && mounted) action(anchor);
        },
        child: icon,
      ),
    );
    return Padding(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final kind in kinds)
            tool(
              kind.label,
              SizedBox.square(
                dimension: AppDesign.iconSize,
                child: PiecePicture(kind),
              ),
              (_) => _change(tile, tile.withControl(kind)),
              selected: kind == now,
            ),
          if (mixes.isNotEmpty)
            tool(
              'Which mix',
              const Icon(Icons.call_split),
              (anchor) => unawaited(_chooseMix(anchor, tile, mixes)),
              selected: tile.control == MusicianControl.level,
            ),
          if (tile.control == MusicianControl.shortcut)
            tool(
              'Change button',
              const Icon(Icons.edit_outlined),
              (_) => unawaited(_changeButton(tile)),
            ),
          if (tile.control == MusicianControl.group) ...[
            tool(
              'Channels',
              const Icon(Icons.checklist),
              (anchor) => unawaited(_chooseMembers(anchor, tile)),
            ),
            tool(
              'Name',
              const Icon(Icons.edit_outlined),
              (_) => unawaited(_nameGroup(tile)),
            ),
          ],
          if (tile.button case final button?)
            tool(
              'Change button',
              const Icon(Icons.edit_outlined),
              (anchor) => unawaited(
                showButtonOptions(
                  anchor,
                  controller,
                  LayoutEdit.piecePlace(button),
                  button,
                ),
              ),
            ),
          tool(
            'Remove',
            const Icon(Icons.delete_outline),
            (_) => edit.putPiece(tile, null),
          ),
        ],
      ),
    );
  }

  void _change(MusicianTile tile, MusicianTile next) {
    if (edit.putPiece(tile, next)) return;
    showConsoleNotice(
      context,
      const ConsoleNotice('No room here.', problem: true),
    );
  }

  Future<void> _changeButton(MusicianTile tile) async {
    final next = await editPieceButton(context, controller, tile);
    if (next != null && edit.active && mounted) edit.putPiece(tile, next);
  }

  Future<void> _chooseMembers(BuildContext anchor, MusicianTile tile) async {
    final members = await chooseGroupMembers(anchor, controller, tile.members);
    if (members.isEmpty ||
        listEquals(members, tile.members) ||
        !edit.active ||
        !mounted) {
      return;
    }
    edit.putPiece(tile, tile.withGroup(members: members));
  }

  Future<void> _nameGroup(MusicianTile tile) async {
    final name = await showConsoleNameDialog(
      context,
      title: 'Group name',
      confirmLabel: 'Save',
      initialValue: tile.caption,
      fieldLabel: 'Name',
      maxLength: 32,
    );
    if (name == null || !edit.active || !mounted) return;
    final caption = name.trim();
    if (caption != tile.caption) {
      edit.putPiece(tile, tile.withGroup(caption: caption));
    }
  }

  /// A fader shows the open mix, or always the same one.
  Future<void> _chooseMix(
    BuildContext anchor,
    MusicianTile tile,
    Map<String, String> mixes,
  ) async {
    final chosen = await showAnchoredMenu<String>(anchor, [
      for (final MapEntry(key: mix, value: name) in {
        '': 'The open mix',
        ...mixes,
      }.entries)
        PopupMenuItem(
          value: mix,
          child: Row(
            children: [
              Expanded(child: Text(name)),
              if (mix == tile.mix) const Icon(Icons.check),
            ],
          ),
        ),
    ]);
    if (chosen == null || chosen == tile.mix || !edit.active || !mounted) {
      return;
    }
    _change(
      tile,
      chosen.isEmpty
          ? tile.withControl(MusicianControl.fader)
          : tile.withControl(MusicianControl.level, mix: chosen),
    );
  }
}

/// Draws [child] over the page at full size, next to the piece at [rect].
class _BesidePiece extends StatefulWidget {
  final Rect rect;
  final Widget child;
  const _BesidePiece({required this.rect, required this.child});

  @override
  State<_BesidePiece> createState() => _BesidePieceState();
}

class _BesidePieceState extends State<_BesidePiece> {
  final _portal = OverlayPortalController()..show();

  @override
  Widget build(BuildContext context) => OverlayPortal.overlayChildLayoutBuilder(
    controller: _portal,
    overlayChildBuilder: (context, info) {
      final p = ConsolePalette.of(context);
      Rect global(Rect rect) =>
          MatrixUtils.transformRect(info.childPaintTransform, rect);
      return CustomSingleChildLayout(
        delegate: _BesideLayout(
          global(widget.rect),
          global(Offset.zero & info.childSize),
        ),
        child: Material(
          color: p.panel,
          elevation: 12,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.radius,
            side: BorderSide(color: p.panelLine),
          ),
          clipBehavior: Clip.antiAlias,
          child: widget.child,
        ),
      );
    },
    child: const SizedBox.expand(),
  );
}

/// Below the piece, else above it, else over its lower part.
class _BesideLayout extends SingleChildLayoutDelegate {
  final Rect piece, screen;
  const _BesideLayout(this.piece, this.screen);

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints constraints) =>
      constraints.loosen();

  @override
  Offset getPositionForChild(Size size, Size child) {
    // Clear of the handles on the corners.
    const gap = AppDesign.spaceMd;
    final below = piece.bottom + gap, above = piece.top - gap - child.height;
    return Offset(
      (piece.center.dx - child.width / 2).clamp(
        AppDesign.spaceXs,
        math.max(
          AppDesign.spaceXs,
          size.width - child.width - AppDesign.spaceXs,
        ),
      ),
      below + child.height <= screen.bottom
          ? below
          : above >= screen.top
          ? above
          : math.max(screen.top, piece.bottom - gap * 2 - child.height),
    );
  }

  @override
  bool shouldRelayout(_BesideLayout old) =>
      old.piece != piece || old.screen != screen;
}
