part of 'layout_panel.dart';

/// Takes pieces from the panel to a page.
typedef PieceDrop = ({
  LayoutDrag? Function(MusicianTile piece, Offset at) carry,
  void Function(MusicianTile piece) add,
});

/// What can be put on a page built from pieces: first the kind, then what it
/// is for. A tap puts it at the first free place, a drag where it is dropped.
/// A tap on a channel that is there takes it off again.
class _PiecesTab extends StatefulWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final PieceDrop drop;
  const _PiecesTab(this.controller, this.gestures, this.drop);

  @override
  State<_PiecesTab> createState() => _PiecesTabState();
}

class _PiecesTabState extends State<_PiecesTab> {
  MixerController get controller => widget.controller;
  LayoutEdit get edit => controller.edit;

  /// The channels chosen for a new group, in the order they were chosen.
  final _members = <String>[];

  /// Whether this mixer can set levels and mutes from a button.
  bool _setsLevels = false;

  @override
  void initState() {
    super.initState();
    unawaited(_inspect());
  }

  Future<void> _inspect() async {
    final catalog = controller.layoutCatalog([
      for (final option in controller.layerChannels) option.key,
    ]);
    if (catalog == null || catalog.mixes.isEmpty) return;
    final menu = await catalog.inspectActions?.call();
    if (mounted && menu?.unavailable == null && menu != null) {
      setState(() => _setsLevels = true);
    }
  }

  static const _least = AppDesign.touchTarget + AppDesign.spaceLg;

  static MusicianTile _new(
    MusicianControl control, {
    String? strip,
    CustomButton? button,
    List<String> members = const [],
  }) => MusicianTile(
    control: control,
    strip: strip,
    button: button,
    members: members,
    x: 0,
    y: 0,
    width: control.normal.$1,
    height: control.normal.$2,
  );

  /// A tile to tap or to drag onto the page.
  Widget _source(MusicianTile piece, Widget Function(VoidCallback add) tile) =>
      Builder(
        builder: (context) => Listener(
          onPointerDown: (event) => widget.gestures.press(
            context,
            event,
            (at) => widget.drop.carry(piece, at),
            axis: event.kind == PointerDeviceKind.mouse
                ? null
                : Axis.horizontal,
            patient: true,
          ),
          child: tile(() => widget.drop.add(piece)),
        ),
      );

  List<MusicianTile> get _here => controller.musicianLayout?.tiles ?? const [];

  Widget _channels(MusicianControl kind) {
    final here = {
      for (final tile in _here)
        if (tile.control == kind) ?tile.strip: tile,
    };
    final meters = _here
        .where((tile) => tile.control == MusicianControl.meters)
        .firstOrNull;
    final options = [
      for (final channel in controller.pageOptions)
        if (controller.hasPiece(_new(kind, strip: channel.key))) channel,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (kind == MusicianControl.meter)
          _source(
            _new(MusicianControl.meters),
            (add) => _Tile(
              label:
                  '${meters == null ? 'Add' : 'Remove'} '
                  'the meters of all channels',
              caption: 'All channels',
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              selected: meters != null,
              onTap: meters == null ? add : () => edit.putPiece(meters, null),
              child: const SizedBox(
                width: AppDesign.touchTarget * 2,
                height: AppDesign.spaceXl,
                child: PiecePicture(MusicianControl.meters),
              ),
            ),
          ),
        for (final group in StripKind.values)
          if ([
                for (final channel in options)
                  if (controller.stripKind(channel) == group) channel,
              ]
              case final channels when channels.isNotEmpty) ...[
            _Heading(group.label),
            _Tiles(
              least: _least,
              children: [
                for (final channel in channels)
                  _source(_new(kind, strip: channel.key), (add) {
                    final there = here[channel.key];
                    return _ChannelTile(
                      channel,
                      label:
                          '${there == null ? 'Add' : 'Remove'} '
                          '${channel.name} ${kind.label.toLowerCase()}',
                      icon: there == null ? null : Icons.check,
                      selected: there != null,
                      onTap: there == null
                          ? add
                          : () => edit.putPiece(there, null),
                    );
                  }),
              ],
            ),
          ],
      ],
    );
  }

  /// Tap the channels, then put their fader on the page.
  Widget _group() {
    final channels = [
      for (final channel in controller.pageOptions)
        if (channel.channel != null && !channel.master) channel,
    ];
    final members = [
      for (final key in _members)
        if (channels.any((channel) => channel.key == key)) key,
    ];
    Widget add(VoidCallback? onTap) => _Tile(
      label: 'Add group fader',
      caption: 'Add group',
      reason: onTap == null ? 'Choose channels first' : null,
      height: AppDesign.controlHeight + AppDesign.spaceLg,
      onTap: onTap,
      child: const SizedBox.square(
        dimension: AppDesign.space2xl,
        child: PiecePicture(MusicianControl.group),
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: AppDesign.spaceXs),
        if (members.isEmpty)
          add(null)
        else
          _source(
            _new(MusicianControl.group, members: List.unmodifiable(members)),
            (put) => add(() {
              put();
              setState(_members.clear);
            }),
          ),
        for (final group in StripKind.values)
          if ([
                for (final channel in channels)
                  if (controller.stripKind(channel) == group) channel,
              ]
              case final channels when channels.isNotEmpty) ...[
            _Heading(group.label),
            _Tiles(
              least: _least,
              children: [
                for (final channel in channels)
                  _ChannelTile(
                    channel,
                    selected: members.contains(channel.key),
                    onTap: () => setState(() {
                      if (!_members.remove(channel.key) &&
                          members.length < MusicianLayout.maxActions) {
                        _members.add(channel.key);
                      }
                    }),
                  ),
              ],
            ),
          ],
      ],
    );
  }

  Widget _button(ButtonAction action, {Color? foot}) {
    final there = _here
        .where(
          (tile) => switch (tile.button?.actions) {
            [final only] =>
              only.kind == action.kind &&
                  only.target == action.target &&
                  only.to == action.to,
            _ => false,
          },
        )
        .lastOrNull;
    return _source(
      // The ID is new for each one that is added.
      _new(
        MusicianControl.button,
        button: CustomButton(CustomButton.newId(), [action]),
      ),
      (add) => _Tile(
        label:
            '${there == null ? 'Add' : 'Remove'} ${buttonActionLabel(action)}',
        caption: action.kind == ButtonKind.muteGroup && action.name.length < 3
            ? 'Group ${action.name}'
            : action.name,
        height: AppDesign.controlHeight + AppDesign.spaceLg,
        foot: foot,
        selected: there != null,
        onTap: there == null ? add : () => edit.putPiece(there, null),
        child: Icon(
          there == null ? buttonActionIcon(controller, action) : Icons.check,
          size: AppDesign.iconSize,
        ),
      ),
    );
  }

  Future<void> _levels() async {
    final piece = await editPieceButton(context, controller, null);
    if (piece != null && mounted && edit.active) widget.drop.add(piece);
  }

  Widget _buttons() {
    final palette = ConsolePalette.of(context);
    final channels = controller.pageOptions;
    final main = controller.store.masterProcessingTarget;
    final [...groups] = buttonChoices(controller);
    final mutes = groups.where(
      (group) => group.$2.first.kind == ButtonKind.muteGroup,
    );
    List<Widget> section(String label, List<Widget> tiles) => [
      if (tiles.isNotEmpty) ...[
        _Heading(label),
        _Tiles(least: _least, children: tiles),
      ],
    ];
    List<Widget> keys((String, List<ButtonAction>) group) =>
        section(group.$1, [for (final action in group.$2) _button(action)]);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final group in mutes) ...keys(group),
        for (final (label, kind) in const [
          ('Mute', ButtonKind.mute),
          ('Solo', ButtonKind.solo),
        ])
          ...section(label, [
            for (final channel in channels)
              if (edit.hasRow(
                channel,
                kind == ButtonKind.mute ? StripElement.mute : StripElement.solo,
              ))
                _button(
                  ButtonAction(kind, channel.key, channel.name),
                  foot: mixerTapeColor(palette, channel),
                ),
            if (kind == ButtonKind.mute || controller.store.showMasterSolo)
              _button(
                ButtonAction(kind, main, controller.master.name),
                foot: palette.bus,
              ),
          ]),
        for (final group in groups)
          if (!mutes.contains(group)) ...keys(group),
        if (_setsLevels)
          ...section('Levels', [
            _Tile(
              label: 'Add a button that sets levels',
              caption: 'Set levels',
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              onTap: () => unawaited(_levels()),
              child: const Icon(Icons.playlist_play, size: AppDesign.iconSize),
            ),
          ]),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final layout = controller.musicianLayout;
    final kind = edit.pieceKind;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: AppDesign.spaceXs),
        Row(
          spacing: AppDesign.spaceXs,
          children: [
            for (final option in [
              ...channelPieces,
              MusicianControl.group,
              MusicianControl.button,
            ])
              Expanded(
                child: _Tile(
                  label: option.label,
                  caption: option.label,
                  height: AppDesign.controlHeight + AppDesign.spaceXl,
                  selected: option == kind,
                  onTap: () => setState(() => edit.pieceKind = option),
                  child: SizedBox.square(
                    dimension: AppDesign.space2xl,
                    child: PiecePicture(option),
                  ),
                ),
              ),
          ],
        ),
        switch (kind) {
          MusicianControl.button => _buttons(),
          MusicianControl.group => _group(),
          _ => _channels(kind),
        },
        if (layout != null) ...[
          const _Heading('Beside the page'),
          _Tiles(
            least: _least,
            children: [
              _Tile(
                label: 'Main strip',
                caption: 'Main',
                on: layout.main,
                foot: ConsolePalette.of(context).bus,
                height: AppDesign.controlHeight + AppDesign.spaceLg,
                onTap: () => edit.putPieces(
                  layout.withTiles(layout.tiles, main: !layout.main),
                ),
                child: const SizedBox.square(
                  dimension: AppDesign.space2xl,
                  child: PiecePicture(MusicianControl.strip),
                ),
              ),
            ],
          ),
        ],
      ],
    );
  }
}
