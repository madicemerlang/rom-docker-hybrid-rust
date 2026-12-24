--使用Local 可以避免一直去global查找
local _Game = Game

-- ============================================================================
-- Multi-Touch Controller (Android fingerId-based)
-- Supports simultaneous:
--   1) Virtual joystick movement (left half, non-UI) + UI/skill buttons
--   2) Virtual joystick movement + 3D camera rotation (right half, non-UI)
--   3) 2-finger pinch-to-zoom (non-UI)
--   4) Native single-finger tap-to-click (monsters, NPCs, pets, ground)
-- ============================================================================
local MT_Initialized = false
local MT_HookedExtra = false
local MT_ExtraListener = nil
local MT_SelfSuppressed = false
local MT_Fingers = {}           -- [fingerId] = { id, startX, startY, x, y, dx, dy, movedDist, startedOnUI, inLeftZone, role }
local MT_SeenThisFrame = {}
local MT_JoystickFingerId = nil
local MT_JoystickActive = false
local MT_CameraFingerId = nil
local MT_CamPitch = nil
local MT_CamYaw = nil
local MT_CamRoll = nil
local MT_ZoomFinger1 = nil
local MT_ZoomFinger2 = nil
local MT_ZoomPrevDist = nil
local MT_ScreenPos = nil
local MT_CamEuler = nil

local function MT_SuppressCSharp(inputMgr)
	if not MT_SelfSuppressed and inputMgr ~= nil then
		MT_SelfSuppressed = true
		inputMgr.disable = true
	end
end

local function MT_UnsuppressCSharp(inputMgr)
	if MT_SelfSuppressed then
		MT_SelfSuppressed = false
		if inputMgr ~= nil then
			inputMgr.disable = false
		end
	end
end

local function MT_StopJoystick()
	MT_JoystickFingerId = nil
	if MT_JoystickActive then
		MT_JoystickActive = false
		if _Game.Myself ~= nil and _Game.Input_JoyStickEnd ~= nil then
			_Game.Input_JoyStickEnd()
		end
	end
end

local function MT_ResetAll(inputMgr)
	MT_StopJoystick()
	MT_CameraFingerId = nil
	MT_CamPitch = nil
	MT_CamYaw = nil
	MT_CamRoll = nil
	MT_ZoomFinger1 = nil
	MT_ZoomFinger2 = nil
	MT_ZoomPrevDist = nil
	for k in pairs(MT_Fingers) do
		MT_Fingers[k] = nil
	end
	MT_UnsuppressCSharp(inputMgr)
end

local function MT_IsPointOverUI(px, py)
	if UICamera == nil then
		return false
	end
	if MT_ScreenPos == nil then
		MT_ScreenPos = Vector3(px, py, 0)
	else
		MT_ScreenPos:Set(px, py, 0)
	end
	local ok, hit = pcall(UICamera.Raycast, MT_ScreenPos)
	if ok and hit then
		return true
	end
	return false
end

local function MT_TryHookExtraInputListener()
	if MT_HookedExtra then
		return
	end
	if FunctionSystem ~= nil and FunctionSystem.SetExtraInputListener ~= nil and FunctionSystem.ClearExtraInputListener ~= nil then
		MT_HookedExtra = true
		local origSet = FunctionSystem.SetExtraInputListener
		local origClear = FunctionSystem.ClearExtraInputListener
		FunctionSystem.SetExtraInputListener = function(listener, immediately)
			MT_ExtraListener = listener
			return origSet(listener, immediately)
		end
		FunctionSystem.ClearExtraInputListener = function(listener)
			if MT_ExtraListener == listener or listener == nil then
				MT_ExtraListener = nil
			end
			return origClear(listener)
		end
	end
end

local function MT_UpdateJoystick(f, screenH, dpi)
	local camObj = Camera or (UnityEngine and UnityEngine.Camera)
	local cam = camObj and camObj.main or nil
	if cam == nil or _Game.Myself == nil then
		return
	end
	local dx = f.x - f.startX
	local dy = f.y - f.startY
	local dist = math.sqrt(dx * dx + dy * dy)
	if dist < 2 then
		return
	end
	local nx = dx / dist
	local ny = dy / dist
	-- Floating joystick clamp so reversing direction feels instant
	local maxRadius = math.max(screenH * 0.10, dpi * 0.45)
	if dist > maxRadius then
		local excess = dist - maxRadius
		f.startX = f.startX + nx * excess
		f.startY = f.startY + ny * excess
	end
	local camYaw = cam.transform.eulerAngles.y
	local rad = camYaw * 0.017453292519943295 -- pi / 180
	local cosY = math.cos(rad)
	local sinY = math.sin(rad)
	local worldX = nx * cosY + ny * sinY
	local worldZ = -nx * sinY + ny * cosY
	MT_JoystickActive = true
	_Game.Input_JoyStick(worldX, 0, worldZ)
end

local function MT_UpdateCamera(f, inputMgr, screenW)
	if f.dx == 0 and f.dy == 0 then
		return
	end
	local camCtrl = CameraController.Instance or CameraController.singletonInstance
	if camCtrl == nil then
		return
	end
	if MT_CamYaw == nil then
		local euler = camCtrl.cameraRotationEuler
		MT_CamPitch = euler.x
		if MT_CamPitch > 180.0 then
			MT_CamPitch = MT_CamPitch - 360.0
		end
		MT_CamYaw = euler.y
		MT_CamRoll = euler.z
	end
	local rotDegPerPx = 180.0 / math.max(screenW * 0.5, 320.0)
	MT_CamYaw = MT_CamYaw + f.dx * rotDegPerPx
	local is3D = (inputMgr.model == InputManager.Model.CAMERA3D)
	if is3D then
		MT_CamPitch = MT_CamPitch - f.dy * rotDegPerPx * 0.7
		local minPitch = 5.0
		local maxPitch = 80.0
		local rotMin = inputMgr.cameraRotationMin
		local rotMax = inputMgr.cameraRotationMax
		if rotMin ~= nil and rotMax ~= nil and rotMax.x > rotMin.x then
			minPitch = rotMin.x
			maxPitch = rotMax.x
		end
		if MT_CamPitch < minPitch then
			MT_CamPitch = minPitch
		elseif MT_CamPitch > maxPitch then
			MT_CamPitch = maxPitch
		end
	end
	if MT_CamEuler == nil then
		MT_CamEuler = Vector3(MT_CamPitch, MT_CamYaw, MT_CamRoll)
	else
		MT_CamEuler:Set(MT_CamPitch, MT_CamYaw, MT_CamRoll)
	end
	-- Use 1-arg RotateTo(Vector3) which matches SLua overload (argc=2) and works in both DEFAULT and CAMERA3D
	camCtrl:RotateTo(MT_CamEuler)
end

local function MT_UpdateZoom(f1, f2, inputMgr, dpi)
	if inputMgr.disableZoom > 0 then
		return
	end
	local camCtrl = CameraController.Instance or CameraController.singletonInstance
	if camCtrl == nil then
		return
	end
	local dx = f1.x - f2.x
	local dy = f1.y - f2.y
	local curDist = math.sqrt(dx * dx + dy * dy)
	if MT_ZoomPrevDist ~= nil then
		local deltaDist = curDist - MT_ZoomPrevDist
		if deltaDist ~= 0 then
			local zoomOneInch = inputMgr.zoomOneInch
			if zoomOneInch == nil or zoomOneInch <= 0 then
				zoomOneInch = 1.0
			end
			local zoomOneDist = math.max(dpi * zoomOneInch, 150.0)
			camCtrl.zoom = camCtrl.zoom + (deltaDist / zoomOneDist)
		end
	end
	MT_ZoomPrevDist = curDist
end

local function MT_Update()
	local _Input = Input or (UnityEngine and UnityEngine.Input)
	if _Input == nil or not _Input.touchSupported then
		return
	end
	local inputMgr = _Game.InputManager
	if inputMgr == nil then
		MT_ResetAll(nil)
		return
	end

	if not MT_Initialized then
		MT_Initialized = true
		pcall(function()
			_Input.multiTouchEnabled = true
		end)
		if UICamera ~= nil and UICamera.mainCamera ~= nil then
			pcall(function()
				UICamera.mainCamera.allowMultiTouch = true
			end)
		end
	end
	MT_TryHookExtraInputListener()

	-- Yield completely outside normal gameplay (loading, character select, photograph mode, AoE ground target, or external input lock)
	local model = inputMgr.model
	local isGameplayModel = (model == InputManager.Model.DEFAULT or model == InputManager.Model.CAMERA3D)
	local camObj = Camera or (UnityEngine and UnityEngine.Camera)
	local mainCam = camObj and camObj.main or nil
	if _Game.Myself == nil or not isGameplayModel or MT_ExtraListener ~= nil or mainCam == nil then
		MT_ResetAll(inputMgr)
		return
	end
	if not MT_SelfSuppressed and inputMgr.disable then
		MT_ResetAll(nil)
		return
	end

	local touchCount = _Input.touchCount
	if touchCount <= 0 then
		if MT_SelfSuppressed or MT_JoystickActive or MT_JoystickFingerId ~= nil or MT_CameraFingerId ~= nil or MT_ZoomFinger1 ~= nil or next(MT_Fingers) ~= nil then
			MT_ResetAll(inputMgr)
		end
		return
	end

	local _Screen = Screen or (UnityEngine and UnityEngine.Screen)
	local screenW = (_Screen ~= nil and _Screen.width > 0) and _Screen.width or 1280
	local screenH = (_Screen ~= nil and _Screen.height > 0) and _Screen.height or 720
	local dpi = (_Screen ~= nil and _Screen.dpi ~= nil and _Screen.dpi > 0) and _Screen.dpi or 300
	local dragThreshold = math.max(12.0, dpi * 0.045)
	local leftSplitX = screenW * 0.45

	for k in pairs(MT_SeenThisFrame) do
		MT_SeenThisFrame[k] = nil
	end

	local _TouchPhase = TouchPhase or (UnityEngine and UnityEngine.TouchPhase)
	local phaseBegan = _TouchPhase and _TouchPhase.Began or 0
	local phaseEnded = _TouchPhase and _TouchPhase.Ended or 3
	local phaseCanceled = _TouchPhase and _TouchPhase.Canceled or 4

	for i = 0, touchCount - 1 do
		local t = _Input.GetTouch(i)
		local fid = t.fingerId
		local pos = t.position
		local px = pos.x
		local py = pos.y
		local phase = t.phase

		if phase == phaseEnded or phase == phaseCanceled then
			-- Release immediately
			if fid == MT_JoystickFingerId then
				MT_StopJoystick()
			end
			if fid == MT_CameraFingerId then
				MT_CameraFingerId = nil
				MT_CamPitch = nil
				MT_CamYaw = nil
				MT_CamRoll = nil
			end
			if fid == MT_ZoomFinger1 or fid == MT_ZoomFinger2 then
				MT_ZoomFinger1 = nil
				MT_ZoomFinger2 = nil
				MT_ZoomPrevDist = nil
			end
			MT_Fingers[fid] = nil
		else
			MT_SeenThisFrame[fid] = true
			local f = MT_Fingers[fid]
			if f == nil or phase == phaseBegan then
				local onUI = MT_IsPointOverUI(px, py)
				f = {
					id = fid,
					startX = px,
					startY = py,
					x = px,
					y = py,
					dx = 0,
					dy = 0,
					movedDist = 0,
					startedOnUI = onUI,
					inLeftZone = (px < leftSplitX),
					role = onUI and "ui" or "pending",
				}
				MT_Fingers[fid] = f
			else
				f.dx = px - f.x
				f.dy = py - f.y
				f.x = px
				f.y = py
				local sdx = px - f.startX
				local sdy = py - f.startY
				local d = math.sqrt(sdx * sdx + sdy * sdy)
				if d > f.movedDist then
					f.movedDist = d
				end
			end
		end
	end

	-- Cleanup any finger that disappeared without an Ended event
	for fid in pairs(MT_Fingers) do
		if not MT_SeenThisFrame[fid] then
			if fid == MT_JoystickFingerId then
				MT_StopJoystick()
			end
			if fid == MT_CameraFingerId then
				MT_CameraFingerId = nil
				MT_CamPitch = nil
				MT_CamYaw = nil
				MT_CamRoll = nil
			end
			if fid == MT_ZoomFinger1 or fid == MT_ZoomFinger2 then
				MT_ZoomFinger1 = nil
				MT_ZoomFinger2 = nil
				MT_ZoomPrevDist = nil
			end
			MT_Fingers[fid] = nil
		end
	end

	-- Categorize active fingers
	local activeCount = 0
	local uiCount = 0
	local freeWorld = {}
	local anyWorldDragged = false

	for fid, f in pairs(MT_Fingers) do
		activeCount = activeCount + 1
		if f.startedOnUI then
			uiCount = uiCount + 1
		else
			if f.movedDist >= dragThreshold then
				anyWorldDragged = true
			end
			if fid ~= MT_JoystickFingerId then
				freeWorld[#freeWorld + 1] = f
			end
		end
	end

	if activeCount == 0 then
		MT_ResetAll(inputMgr)
		return
	end

	-- Decide whether to suppress C# RO.InputManager:
	-- Keep C# active ONLY for a 1-finger non-UI tap that hasn't dragged yet (preserves native click on NPCs/Monsters/Pets/Ground).
	if activeCount >= 2 or uiCount >= 1 or anyWorldDragged or MT_JoystickFingerId ~= nil or MT_CameraFingerId ~= nil or MT_ZoomFinger1 ~= nil then
		MT_SuppressCSharp(inputMgr)
	end

	-- Validate zoom fingers
	if MT_ZoomFinger1 ~= nil and MT_ZoomFinger2 ~= nil then
		if MT_Fingers[MT_ZoomFinger1] == nil or MT_Fingers[MT_ZoomFinger2] == nil then
			MT_ZoomFinger1 = nil
			MT_ZoomFinger2 = nil
			MT_ZoomPrevDist = nil
		end
	end

	-- 1) Pinch-Zoom vs Joystick+Camera disambiguation when 2+ non-joystick world fingers exist
	local waitForPinchCheck = false
	if MT_ZoomFinger1 == nil and #freeWorld >= 2 and inputMgr.disableZoom <= 0 then
		local f1 = freeWorld[1]
		local f2 = freeWorld[2]
		if MT_JoystickFingerId ~= nil then
			-- Already walking with joystick, 2 extra world fingers => pinch-zoom!
			MT_CameraFingerId = nil
			MT_ZoomFinger1 = f1.id
			MT_ZoomFinger2 = f2.id
			MT_ZoomPrevDist = nil
			f1.role = "zoom"
			f2.role = "zoom"
		elseif f1.inLeftZone == f2.inLeftZone then
			-- Both fingers in same half (e.g. 2 fingers on right/center or both left) => pinch-zoom
			MT_CameraFingerId = nil
			MT_ZoomFinger1 = f1.id
			MT_ZoomFinger2 = f2.id
			MT_ZoomPrevDist = nil
			f1.role = "zoom"
			f2.role = "zoom"
		else
			-- One finger in left zone, one in right zone:
			-- Give a brief grace window if neither has been assigned yet, so cross-screen pinch-zoom isn't stolen by joystick
			local v1x, v1y = f1.x - f1.startX, f1.y - f1.startY
			local v2x, v2y = f2.x - f2.startX, f2.y - f2.startY
			local startDist = math.sqrt((f1.startX - f2.startX) ^ 2 + (f1.startY - f2.startY) ^ 2)
			local curDist = math.sqrt((f1.x - f2.x) ^ 2 + (f1.y - f2.y) ^ 2)
			local distDelta = math.abs(curDist - startDist)
			local dot = v1x * v2x + v1y * v2y
			local minMove = math.min(f1.movedDist, f2.movedDist)
			local maxMove = math.max(f1.movedDist, f2.movedDist)
			if minMove >= dragThreshold * 0.7 and distDelta >= dragThreshold * 1.0 and dot < 0 then
				MT_CameraFingerId = nil
				MT_CamPitch = nil
				MT_CamYaw = nil
				MT_CamRoll = nil
				MT_ZoomFinger1 = f1.id
				MT_ZoomFinger2 = f2.id
				MT_ZoomPrevDist = curDist
				f1.role = "zoom"
				f2.role = "zoom"
			elseif MT_CameraFingerId == nil and f1.role == "pending" and f2.role == "pending" and maxMove < dragThreshold * 1.6 then
				waitForPinchCheck = true
			end
		end
	end

	-- 2) Assign Joystick finger (any pending left-zone non-UI finger that moved past threshold)
	if not waitForPinchCheck and MT_JoystickFingerId == nil and inputMgr.disableMove <= 0 then
		for i = 1, #freeWorld do
			local f = freeWorld[i]
			if f.role == "pending" and f.inLeftZone and f.movedDist >= dragThreshold then
				MT_JoystickFingerId = f.id
				f.role = "joystick"
				MT_SuppressCSharp(inputMgr)
				break
			end
		end
	end

	-- 3) Assign 3D Camera Rotation finger (any pending right-zone non-UI finger that moved past threshold)
	if not waitForPinchCheck and MT_CameraFingerId == nil and MT_ZoomFinger1 == nil then
		for i = 1, #freeWorld do
			local f = freeWorld[i]
			if f.role == "pending" and (not f.inLeftZone) and f.movedDist >= dragThreshold then
				MT_CameraFingerId = f.id
				MT_CamPitch = nil
				MT_CamYaw = nil
				MT_CamRoll = nil
				f.role = "camera"
				MT_SuppressCSharp(inputMgr)
				break
			end
		end
	end

	-- 4) Execute active roles simultaneously
	if MT_JoystickFingerId ~= nil then
		if inputMgr.disableMove > 0 then
			MT_StopJoystick()
		else
			local jf = MT_Fingers[MT_JoystickFingerId]
			if jf ~= nil then
				MT_UpdateJoystick(jf, screenH, dpi)
			else
				MT_StopJoystick()
			end
		end
	end

	if MT_ZoomFinger1 ~= nil and MT_ZoomFinger2 ~= nil then
		local z1 = MT_Fingers[MT_ZoomFinger1]
		local z2 = MT_Fingers[MT_ZoomFinger2]
		if z1 ~= nil and z2 ~= nil then
			MT_UpdateZoom(z1, z2, inputMgr, dpi)
		else
			MT_ZoomFinger1 = nil
			MT_ZoomFinger2 = nil
			MT_ZoomPrevDist = nil
		end
	elseif MT_CameraFingerId ~= nil then
		local cf = MT_Fingers[MT_CameraFingerId]
		if cf ~= nil then
			MT_UpdateCamera(cf, inputMgr, screenW)
		else
			MT_CameraFingerId = nil
		end
	end
end

-- ============================================================================
-- Auto-Quest Runner (Auto-Talk NPC, Auto-Pickup/Collect/Use, Auto-Attack Monster)
-- Triggered when player taps a quest in HUD or Quest Manual.
-- Stops automatically when quest step finishes, player moves manually, or dies.
-- ============================================================================
local AQ_State = nil
local AQ_NextCheckTime = 0
local AQ_CheckInterval = 0.3

local function AQ_CollectIds(val)
	local ids = {}
	if type(val) == "number" then
		ids[1] = val
	elseif type(val) == "table" then
		for i = 1, #val do
			if type(val[i]) == "number" then
				ids[#ids + 1] = val[i]
			end
		end
	end
	return ids
end

local function AQ_FindTargetCreature(myPos, uid, groupId, idList, maxRange)
	if NSceneNpcProxy == nil or NSceneNpcProxy.Instance == nil then
		return nil
	end
	local filter = function(target)
		if target == nil or target:IsDead() then
			return false
		end
		if target.data and target.data.NoAccessable and target.data:NoAccessable() then
			return false
		end
		if maxRange ~= nil and myPos ~= nil then
			local p = target:GetPosition()
			if p ~= nil then
				local dx = (myPos[1] or myPos.x or 0) - (p[1] or p.x or 0)
				local dz = (myPos[3] or myPos.z or 0) - (p[3] or p.z or 0)
				if dx * dx + dz * dz > maxRange * maxRange then
					return false
				end
			end
		end
		return true
	end

	-- 1. Try uniqueid first
	if uid ~= nil then
		local npcs = NSceneNpcProxy.Instance:FindNpcByUniqueId(uid)
		if npcs ~= nil then
			for i = 1, #npcs do
				if filter(npcs[i]) then
					return npcs[i]
				end
			end
		end
	end

	-- 2. Try groupId
	if groupId ~= nil and NSceneNpcProxy.Instance.FindNearestNpcByGroupID ~= nil then
		local npc = NSceneNpcProxy.Instance:FindNearestNpcByGroupID(myPos, groupId, filter)
		if npc ~= nil then
			return npc
		end
	end

	-- 3. Try each static npc/monster ID
	if idList ~= nil and #idList > 0 then
		local bestNpc = nil
		local bestDistSq = 999999999
		for i = 1, #idList do
			local npc = NSceneNpcProxy.Instance:FindNearestNpc(myPos, idList[i], filter)
			if npc ~= nil then
				local p = npc:GetPosition()
				if p ~= nil and myPos ~= nil then
					local dx = (myPos[1] or myPos.x or 0) - (p[1] or p.x or 0)
					local dz = (myPos[3] or myPos.z or 0) - (p[3] or p.z or 0)
					local d2 = dx * dx + dz * dz
					if d2 < bestDistSq then
						bestDistSq = d2
						bestNpc = npc
					end
				else
					return npc
				end
			end
		end
		if bestNpc ~= nil then
			return bestNpc
		end
	end
	return nil
end

local function AQ_StopAutoBattleIfOwned()
	if AQ_State == nil or not AQ_State.startedAutoBattle then
		return
	end
	AQ_State.startedAutoBattle = false
	if _Game.Myself ~= nil and AQ_State.lockedMonsterIds ~= nil then
		for i = 1, #AQ_State.lockedMonsterIds do
			pcall(function()
				_Game.Myself:Client_UnSetAutoBattleLockID(AQ_State.lockedMonsterIds[i])
			end)
		end
	end
	AQ_State.lockedMonsterIds = nil
	if _Game.AutoBattleManager ~= nil then
		pcall(function()
			_Game.AutoBattleManager:AutoBattleOff()
		end)
	end
end

local function AQ_StartAutoBattleForMonsters(monsterIds)
	if _Game.Myself == nil or _Game.AutoBattleManager == nil or monsterIds == nil or #monsterIds == 0 then
		return false
	end
	-- Release MissionCommand so IdleAI_AutoBattle can take full control
	_Game.Myself:Client_SetMissionCommand(nil)
	_Game.AutoBattleManager:SetController(nil)

	-- Clear previous lock IDs
	local existing = _Game.Myself:Client_GetAutoBattleLockIDs()
	if existing ~= nil then
		local toClear = {}
		for lid in pairs(existing) do
			toClear[#toClear + 1] = lid
		end
		for i = 1, #toClear do
			_Game.Myself:Client_UnSetAutoBattleLockID(toClear[i])
		end
	end

	-- Lock target quest monster IDs and enable auto-battle
	local locked = {}
	for i = 1, #monsterIds do
		local mid = monsterIds[i]
		_Game.Myself:Client_SetAutoBattleLockID(mid)
		locked[#locked + 1] = mid
	end
	_Game.Myself:Client_SetAutoBattle(true)
	_Game.AutoBattleManager:AutoBattleOn()
	if AQ_State ~= nil then
		AQ_State.startedAutoBattle = true
		AQ_State.lockedMonsterIds = locked
	end
	return true
end

local function AQ_IsDialogOpen()
	if FunctionVisitNpc ~= nil and FunctionVisitNpc.Me ~= nil then
		local fv = FunctionVisitNpc.Me()
		if fv ~= nil and fv.visitRef ~= nil and fv.visitRef > 0 then
			return true
		end
	end
	if UIManagerProxy ~= nil and UIManagerProxy.Instance ~= nil and UIViewType ~= nil and UIViewType.DialogLayer ~= nil then
		local ok, layer = pcall(UIManagerProxy.Instance.GetLayerByType, UIManagerProxy.Instance, UIViewType.DialogLayer)
		if ok and layer ~= nil then
			if layer.FindNodeByClassName ~= nil then
				local ok2, node = pcall(layer.FindNodeByClassName, layer, "DialogView")
				if ok2 and node ~= nil then
					return true
				end
			end
			if layer.IsEmpty ~= nil then
				local ok3, empty = pcall(layer.IsEmpty, layer)
				if ok3 and empty == false then
					return true
				end
			elseif layer.nodes ~= nil and #layer.nodes > 0 then
				return true
			end
		end
	end
	return false
end

local function AQ_ClearQuickUseQuest(questId)
	if QuickUseProxy == nil or QuickUseProxy.Instance == nil then
		return
	end
	local queue = QuickUseProxy.Instance:GetQueue(2)
	if queue == nil then
		return
	end
	for i = #queue, 1, -1 do
		local entry = queue[i]
		if entry ~= nil and entry.type == QuickUseProxy.Type.Quest and entry.data ~= nil and entry.data.questData ~= nil and entry.data.questData.id == questId then
			QuickUseProxy.Instance:RemoveQuestData(entry.data)
		end
	end
end

local function AQ_Stop(keepAutoBattle)
	if AQ_State == nil then
		return
	end
	if not keepAutoBattle then
		AQ_StopAutoBattleIfOwned()
	end
	AQ_State = nil
end

local function AQ_Start(questData)
	if questData == nil or questData.id == nil then
		return
	end
	AQ_Stop(false)
	local curMap = (SceneProxy ~= nil and SceneProxy.Instance ~= nil) and SceneProxy.Instance:GetCurMapID() or nil
	AQ_State = {
		questId = questData.id,
		step = questData.step,
		actionCooldownUntil = 0,
		portalCooldownUntil = 0,
		lastMapID = curMap,
		resumeAfterMapTime = 0,
		startedAutoBattle = false,
		lockedMonsterIds = nil,
	}
	AQ_NextCheckTime = 0
end

local function AQ_TryTriggerPortalNear(myPos, targetMapID, onlyNearPos)
	if _Game.Myself == nil or _Game.MapManager == nil or _Game.MapManager.GetExitPointArray == nil then
		return false
	end
	local eps = _Game.MapManager:GetExitPointArray()
	if eps == nil or #eps == 0 then
		return false
	end
	local myX = myPos[1] or myPos.x or 0
	local myZ = myPos[3] or myPos.z or 0

	-- Determine preferred exit point ID if WorldTeleport or AreaTrigger_ExitPoint already picked one
	local preferredEPID = nil
	if _Game.WorldTeleport ~= nil and _Game.WorldTeleport.outterTeleportInfo ~= nil then
		preferredEPID = _Game.WorldTeleport.outterTeleportInfo.epID
	end
	if preferredEPID == nil and _Game.AreaTrigger_ExitPoint ~= nil then
		preferredEPID = _Game.AreaTrigger_ExitPoint.onlyEPID
	end

	local bestEP = nil
	local bestDistSq = 999999
	for i = 1, #eps do
		local ep = eps[i]
		if ep ~= nil and ep.position ~= nil then
			local isInvisible = (_Game.AreaTrigger_ExitPoint ~= nil and _Game.AreaTrigger_ExitPoint.IsInvisible ~= nil and _Game.AreaTrigger_ExitPoint:IsInvisible(ep.ID))
			if not isInvisible then
				local ex = ep.position[1] or 0
				local ez = ep.position[3] or 0
				local dx = myX - ex
				local dz = myZ - ez
				local d2 = dx * dx + dz * dz
				local triggerR = math.max((ep.range or 2.0) + 1.0, 3.0)
				if d2 <= triggerR * triggerR then
					local matches = false
					if preferredEPID ~= nil and ep.ID == preferredEPID then
						matches = true
					elseif targetMapID ~= nil and ep.nextSceneID == targetMapID then
						matches = true
					elseif onlyNearPos ~= nil then
						local qx = onlyNearPos[1] or onlyNearPos.x
						local qz = onlyNearPos[3] or onlyNearPos.z
						if qx ~= nil and qz ~= nil then
							local qdx = qx - ex
							local qdz = qz - ez
							local qr = math.max((ep.range or 2.0) + 2.0, 4.0)
							if qdx * qdx + qdz * qdz <= qr * qr then
								matches = true
							end
						end
					elseif targetMapID ~= nil and preferredEPID == nil then
						-- Check if we are standing right inside an exit portal while stopped on a non-target map
						if not _Game.Myself:IsMoving() then
							matches = true
						end
					end
					if matches and d2 < bestDistSq then
						bestDistSq = d2
						bestEP = ep
					end
				end
			end
		end
	end

	if bestEP ~= nil then
		if _Game.AreaTrigger_ExitPoint ~= nil then
			_Game.AreaTrigger_ExitPoint.currentEP = nil
		end
		_Game.Myself:Client_EnterExitRangeHandler(bestEP)
		return true
	end
	return false
end

local function AQ_Update(time)
	if AQ_State == nil then
		return
	end
	if time < AQ_NextCheckTime then
		return
	end
	AQ_NextCheckTime = time + AQ_CheckInterval

	if _Game.Myself == nil or QuestProxy == nil or QuestProxy.Instance == nil or SceneProxy == nil or SceneProxy.Instance == nil then
		return
	end
	if _Game.Myself:IsDead() then
		AQ_Stop(false)
		return
	end

	-- Re-fetch live quest data to detect step progression / completion
	local qd = QuestProxy.Instance:getQuestDataByIdAndType(AQ_State.questId, SceneQuest_pb.EQUESTLIST_ACCEPT)
	if qd == nil then
		qd = QuestProxy.Instance:getQuestDataByIdAndType(AQ_State.questId)
	end
	if qd == nil or qd.step ~= AQ_State.step then
		-- Quest step completed or changed -> cleanly stop auto-battle & tracking
		AQ_Stop(false)
		return
	end

	local curMapID = SceneProxy.Instance:GetCurMapID()
	local myPos = _Game.Myself:GetPosition()
	if myPos == nil then
		return
	end

	-- Detect map change after crossing a portal and resume walking if MissionCommand isn't active
	if curMapID ~= nil and curMapID ~= AQ_State.lastMapID then
		AQ_State.lastMapID = curMapID
		AQ_State.portalCooldownUntil = time + 1.5
		AQ_State.resumeAfterMapTime = time + 0.8
	end
	if AQ_State.resumeAfterMapTime > 0 and time >= AQ_State.resumeAfterMapTime then
		AQ_State.resumeAfterMapTime = 0
		local ai = _Game.Myself.ai
		local missionAI = ai and ai.autoAI_MissionCommand
		local hasCmd = missionAI ~= nil and (missionAI.currentCommand ~= nil or missionAI.requestCommand ~= nil)
		if not hasCmd and not _Game.Myself:IsMoving() and FunctionQuest ~= nil and FunctionQuest.Me ~= nil then
			FunctionQuest.Me():stopCurrentCmd(qd)
			FunctionQuest.Me():executeQuest(qd)
		end
	end

	-- If on another map, ensure reaching the exit portal triggers the map transition immediately
	if qd.map ~= nil and qd.map ~= 0 and curMapID ~= qd.map then
		if time >= AQ_State.portalCooldownUntil then
			if AQ_TryTriggerPortalNear(myPos, qd.map, nil) then
				AQ_State.portalCooldownUntil = time + 2.5
			end
		end
		return
	end

	local stepType = qd.questDataStepType
	local params = qd.params or {}
	local myX = myPos[1] or myPos.x or 0
	local myZ = myPos[3] or myPos.z or 0

	-- Helper: distance to questData.pos if present
	local distToQuestPos = nil
	if qd.pos ~= nil then
		local qx = qd.pos[1] or qd.pos.x
		local qz = qd.pos[3] or qd.pos.z
		if qx ~= nil and qz ~= nil then
			local dx = myX - qx
			local dz = myZ - qz
			distToQuestPos = math.sqrt(dx * dx + dz * dz)
		end
	end

	-- Same-map quest whose target coordinate is on an ExitPoint (e.g. MOVE / RAID into portal)
	if qd.pos ~= nil and distToQuestPos ~= nil and distToQuestPos <= 4.0 and time >= AQ_State.portalCooldownUntil then
		if AQ_TryTriggerPortalNear(myPos, nil, qd.pos) then
			AQ_State.portalCooldownUntil = time + 2.5
			return
		end
	end

	-- ------------------------------------------------------------------------
	-- 1) AUTO-TALK TO NPC (VISIT, SEAL, TALK, or ITEM targeting an NPC)
	-- One-shot: once dialog is opened (by MissionCommand or by us), stop tracking
	-- immediately so dialogs with options never re-open or loop.
	-- ------------------------------------------------------------------------
	local firstMonsterParam = params.monster
	if type(firstMonsterParam) == "table" then
		firstMonsterParam = firstMonsterParam[1]
	end

	local isNpcItemQuest = (stepType == QuestDataStepType.QuestDataStepType_ITEM and firstMonsterParam ~= nil and Table_Npc ~= nil and Table_Npc[firstMonsterParam] ~= nil and (Table_Monster == nil or Table_Monster[firstMonsterParam] == nil))
	if stepType == QuestDataStepType.QuestDataStepType_VISIT or stepType == QuestDataStepType.QuestDataStepType_SEAL or isNpcItemQuest then
		if AQ_IsDialogOpen() then
			AQ_Stop(false)
			return
		end
		if time < AQ_State.actionCooldownUntil then
			return
		end
		local npcIds = AQ_CollectIds(params.npc)
		if #npcIds == 0 and isNpcItemQuest then
			npcIds = AQ_CollectIds(params.monster)
		end
		local npc = AQ_FindTargetCreature(myPos, params.uniqueid, params.groupId, npcIds, 5.5)
		if npc ~= nil then
			_Game.Myself:Client_SetMissionCommand(nil)
			_Game.Myself:Client_AccessTarget(npc, qd.id, nil, AccessCustomType.Quest)
			AQ_Stop(false)
		end
		return
	end

	if stepType == QuestDataStepType.QuestDataStepType_TALK then
		if AQ_IsDialogOpen() then
			AQ_Stop(false)
			return
		end
		if time < AQ_State.actionCooldownUntil then
			return
		end
		local triggerDist = params.distance or 3.5
		if distToQuestPos == nil or distToQuestPos <= triggerDist then
			if params.dialog ~= nil and FunctionQuest ~= nil and FunctionQuest.Me ~= nil then
				_Game.Myself:Client_SetMissionCommand(nil)
				FunctionQuest.Me():executeTalkQuest(qd)
				AQ_Stop(false)
			else
				local npcIds = AQ_CollectIds(params.npc)
				local npc = AQ_FindTargetCreature(myPos, params.uniqueid, params.groupId, npcIds, 6.0)
				if npc ~= nil then
					_Game.Myself:Client_SetMissionCommand(nil)
					_Game.Myself:Client_AccessTarget(npc, qd.id, nil, AccessCustomType.Quest)
					AQ_Stop(false)
				end
			end
		end
		return
	end

	-- Pause pickup/combat actions while any dialog UI is open
	if AQ_IsDialogOpen() then
		return
	end

	-- ------------------------------------------------------------------------
	-- 2) AUTO-PICKUP / COLLECT / GATHER / USE
	-- ------------------------------------------------------------------------
	if stepType == QuestDataStepType.QuestDataStepType_USE then
		if time < AQ_State.actionCooldownUntil then
			return
		end
		local triggerDist = params.distance or 3.5
		if distToQuestPos ~= nil and distToQuestPos <= triggerDist then
			if qd.staticData ~= nil and qd.staticData.FinishJump ~= nil then
				AQ_State.actionCooldownUntil = time + 2.0
				_Game.Myself:Client_SetMissionCommand(nil)
				AQ_ClearQuickUseQuest(qd.id)
				QuestProxy.Instance:notifyQuestState(qd.id, qd.staticData.FinishJump)
			end
		end
		return
	end

	if stepType == QuestDataStepType.QuestDataStepType_COLLECT or stepType == QuestDataStepType.QuestDataStepType_GATHER then
		local targetIds = AQ_CollectIds(params.monster)
		if #targetIds == 0 then
			targetIds = AQ_CollectIds(params.npc)
		end

		-- Check if GATHER targets an actual combat monster (killed to gather drops)
		local isCombatMonster = false
		if stepType == QuestDataStepType.QuestDataStepType_GATHER and #targetIds > 0 and Table_Monster ~= nil then
			local mData = Table_Monster[targetIds[1]]
			if mData ~= nil and mData.Type ~= "GatherNPC" and mData.Type ~= "NPC" then
				isCombatMonster = true
			end
		end

		if isCombatMonster then
			-- Handle as Auto-Attack monster below
			if not AQ_State.startedAutoBattle then
				local nearMonster = AQ_FindTargetCreature(myPos, params.uniqueid, params.groupId, targetIds, 45.0)
				if nearMonster ~= nil or distToQuestPos == nil or distToQuestPos <= 15.0 then
					AQ_StartAutoBattleForMonsters(targetIds)
				end
			end
			return
		end

		-- Collectible / Gatherable pickup object
		if time < AQ_State.actionCooldownUntil then
			return
		end
		local target = AQ_FindTargetCreature(myPos, params.uniqueid, params.groupId, targetIds, 45.0)
		if target ~= nil then
			if not _Game.Myself:Client_IsCurrentCommand_Skill() then
				_Game.Myself:Client_SetMissionCommand(nil)
				_Game.Myself:Client_LockTarget(target)
				local collectSkillId = GameConfig and GameConfig.NewRole and GameConfig.NewRole.riskskill and GameConfig.NewRole.riskskill[1] or nil
				if collectSkillId ~= nil then
					AQ_State.actionCooldownUntil = time + 1.0
					_Game.Myself:Client_UseSkill(collectSkillId, target)
				else
					AQ_State.actionCooldownUntil = time + 1.5
					_Game.Myself:Client_AccessTarget(target, qd.id, nil, AccessCustomType.Quest)
				end
			end
		end
		return
	end

	-- ------------------------------------------------------------------------
	-- 3) AUTO-ATTACK MONSTER (KILL, ITEM from monster, GUIDELOCKMONSTER)
	-- ------------------------------------------------------------------------
	local isMonsterItemQuest = (stepType == QuestDataStepType.QuestDataStepType_ITEM and firstMonsterParam ~= nil and Table_Monster ~= nil and Table_Monster[firstMonsterParam] ~= nil)
	if stepType == QuestDataStepType.QuestDataStepType_KILL or isMonsterItemQuest or stepType == QuestDataStepType.QuestDataStepType_GUIDELOCKMONSTER then
		if AQ_State.startedAutoBattle then
			-- Ensure auto-battle stays active until quest step finishes
			if _Game.AutoBattleManager ~= nil and not _Game.AutoBattleManager.on then
				_Game.AutoBattleManager:AutoBattleOn()
			end
			return
		end

		local monsterIds = AQ_CollectIds(params.monster)
		local nearMonster = AQ_FindTargetCreature(myPos, params.uniqueid, params.groupId, monsterIds, 45.0)
		if nearMonster ~= nil or distToQuestPos == nil or distToQuestPos <= 15.0 then
			if #monsterIds == 0 and nearMonster ~= nil and nearMonster.data ~= nil and nearMonster.data.staticData ~= nil then
				monsterIds[1] = nearMonster.data.staticData.id
			end
			if #monsterIds > 0 then
				AQ_StartAutoBattleForMonsters(monsterIds)
			elseif nearMonster ~= nil then
				_Game.Myself:Client_LockTarget(nearMonster)
				_Game.AutoBattleManager:SetController(nil)
				_Game.Myself:Client_SetAutoBattle(true)
				_Game.AutoBattleManager:AutoBattleOn()
				AQ_State.startedAutoBattle = true
				AQ_State.lockedMonsterIds = {}
			end
		end
		return
	end
end

_Game.AutoQuestRunner = {
	Start = AQ_Start,
	Stop = AQ_Stop,
}

function Game.Command_ED(cmdID)
	-- TODO
end

-- Test = class("Test")
-- Test.CullingType = 300
-- Test.OptimizeMode = false
-- function Test:ctor(id)
-- 	self.id = id
-- 	local go = GameObject(string.format("Test_%d", id))
-- 	self.transform = go.transform
-- 	Game.CullingObjectManager:_Register(
-- 		Test.CullingType, 
-- 		id, 
-- 		self.transform, 
-- 		1)
-- end
-- local randomVec3 = LuaVector3.zero
-- function Test:RandomPosition()
-- 	randomVec3:Set(
-- 		math.random(-100,100),
-- 		math.random(-100,100),
-- 		math.random(-100,100))
-- 	self.transform.position = randomVec3
-- end
-- function Test:OptiRandomPosition()
-- 	randomVec3:Set(
-- 		math.random(-100,100),
-- 		math.random(-100,100),
-- 		math.random(-100,100))
-- 	Game.CullingObjectManager:_SyncPosition(
-- 		Test.CullingType, 
-- 		self.id, 
-- 		randomVec3[1], 
-- 		randomVec3[2], 
-- 		randomVec3[3])
-- end
-- local test = nil

-- function Game.Test()
-- 	if nil == test then
-- 		test = {}
-- 		for i=1, 50 do
-- 			test[i] = Test.new(i)
-- 		end
-- 	end
-- end

function Game.Update()
	if(_Game.State == _Game.EState.Finished) then
		MT_ResetAll(_Game.InputManager)
		AQ_Stop(false)
		LogUtility.Info("Game.Update() EState.Finished return")
		return
	end

	-- if nil ~= test then
	-- 	Profiler.BeginSample("[Ghost] RandomPosition")
	-- 	for i=1, #test do
	-- 		test[i]:RandomPosition()
	-- 	end
	-- 	Profiler.EndSample()

	-- 	-- local temp = BackwardCompatibilityUtil.CompatibilityMode_V9
	-- 	-- BackwardCompatibilityUtil.CompatibilityMode_V9 = true
	-- 	Profiler.BeginSample("[Ghost] OptiRandomPosition 1")
	-- 	for i=1, #test do
	-- 		test[i]:OptiRandomPosition()
	-- 	end
	-- 	Profiler.EndSample()
	-- 	-- BackwardCompatibilityUtil.CompatibilityMode_V9 = temp
		
	-- 	-- Profiler.BeginSample("[Ghost] OptiRandomPosition 2")
	-- 	-- for i=1, #test do
	-- 	-- 	test[i]:OptiRandomPosition()
	-- 	-- end
	-- 	-- Game.CullingObjectManager:_SyncAll()
	-- 	-- Profiler.EndSample()
	-- end

	-- Profiler.BeginSample("[Ghost] Game.Update")

	-- local memSample = Debug_LuaMemotry.SampleBegin("GameUpdate")

	local time = Time.time
	local deltaTime = Time.deltaTime
	-- 1.
	-- Profiler.BeginSample("[Ghost] DataStructureManager.Update")
	Game.DataStructureManager:Update(time, deltaTime)
	-- Profiler.EndSample()
	-- 2.
	-- Profiler.BeginSample("[Ghost] FunctionSystemManager.Update")
	Game.FunctionSystemManager:Update(time, deltaTime)
	-- Profiler.EndSample()
	-- 3.
	-- Profiler.BeginSample("[Ghost] GUISystemManager.Update")
	Game.GUISystemManager:Update(time, deltaTime)
	-- Profiler.EndSample()
	pcall(MT_Update)
	pcall(AQ_Update, time)
	-- 4. GC
	-- Profiler.BeginSample("[Ghost] GCSystemManager.Update")
	Game.GCSystemManager:Update(time, deltaTime)
	-- Profiler.EndSample()

	-- Debug_LuaMemotry.SampleEnd(memSample)
	-- debug mode
	TablePool.DebugCheck(time, deltaTime)

	-- Profiler.EndSample()
end

function Game.LateUpdate()
	if(_Game.State == _Game.EState.Finished) then
		LogUtility.Info("Game.LateUpdate() EState.Finished return")
		return
	end
	-- Profiler.BeginSample("[Ghost] Game.LateUpdate")

	-- local memSample = Debug_LuaMemotry.SampleBegin("GameLateUpdate")

	local time = Time.time
	local deltaTime = Time.deltaTime

	Game.FunctionSystemManager:LateUpdate(time, deltaTime)

	-- Debug_LuaMemotry.SampleEnd(memSample)

	-- Profiler.EndSample()
end

function Game.OnSceneAwake(sceneInitializer)
end

function Game.OnSceneStart(sceneInitializer)
	MT_ResetAll(_Game.InputManager)
	LogUtility.DebugInfoFormat(sceneInitializer, "<color=green>OnSceneStart({0})</color>", sceneInitializer)
	SceneProxy.Instance:LoadedSceneAwaked()
end

function Game.OnCharacterSelectorStart(selector)
	MT_ResetAll(_Game.InputManager)
	AQ_Stop(false)
	FunctionSelectCharacter.Me():Launch(selector)
end

function Game.OnCharacterSelectorDestroy()
	FunctionSelectCharacter.Me():Shutdown()
end

function Game.SetWeatherInfo(r, g, b, a, scale)
	Game.EnviromentManager:SetWeatherInfo(r, g, b, a, scale)
end

function Game.SetWeatherAnimationEnable(enable)
	Game.EnviromentManager:SetWeatherAnimationEnable(enable)
end

function Game.RegisterGameObject(obj)
	local manager = Game.GameObjectManagers[obj.type]
	local ret = manager:RegisterGameObject(obj)
	LogUtility.DebugInfoFormat(obj, "<color=green>RegisterGameObject({0})</color>: {1}, {2}", obj, obj.type, obj.ID)
	return ret
end

function Game.UnregisterGameObject(obj)
	local manager = Game.GameObjectManagers[obj.type]
	local ret = manager:UnregisterGameObject(obj)
	LogUtility.DebugInfoFormat(obj, "<color=blue>UnregisterGameObject({0})</color>: {1}", obj, ret)
	return ret
end

function Game.Creature_Fire(guid)
	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		return
	end
	creature.skill:Fire(creature)
end

function Game.Creature_Interrupt(guid)
  local creature = SceneCreatureProxy.FindCreature(guid)
  if nil == creature then
    return
  end
  creature.skill:Interrupt(creature)
end

function Game.Creature_Dead(guid)
	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		return
	end
	creature:PlayDeathEffect()
end

function Game.PlayEffect_OneShotAt(path, x, y, z)
	Asset_Effect.PlayOneShotAtXYZ( path, x, y, z )
end

function Game.PlayEffect_OneShotOn(path, parent)
	Asset_Effect.PlayOneShotOn( path, parent )
end

-- input logic begin
function Game.Input_ClickRole(guid)
	-- ManualControlled
	Game.Myself:Client_ManualControlled()

	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		return
	end

	if(creature:GetCreatureType() == Creature_Type.Pet 
		and creature.data:IsCatchNpc_Detail())then
		FunctionVisitNpc.Me():AccessCatchingPet(creature)
		return;
	end

	if(creature:GetCreatureType() == Creature_Type.Pet and creature.IsMyPet and creature:IsMyPet())then
		Game.Myself:Client_LockTarget(creature)
		EventManager.Me():PassEvent("Custom_ClickPetHead")
		return;
	end

	local camp = creature.data:GetCamp()
	if RoleDefines_Camp.ENEMY == camp then
		-- enemy: lock and attack
		Game.Myself:Client_LockTarget(creature)
		if(MyselfProxy.Instance.selectAutoNormalAtk) then
			Game.Myself:Client_AttackTarget(creature)
		end
	elseif RoleDefines_Camp.NEUTRAL == camp then
		-- neutral: lock and access
		Game.Myself:Client_LockTarget(creature)
		Game.Myself:Client_AccessTarget(creature)
	elseif RoleDefines_Camp.FRIEND == camp then
		-- friend: lock
		Game.Myself:Client_LockTarget(creature)
	end
end

function Game.Input_ClickObject(obj)
	LogUtility.InfoFormat("<color=yellow>Input_ClickObject: </color>{0}, {1}, {2}", 
		obj.type, 
		obj.ID,
		obj.name)
	local objType = obj.type
	if Game.GameObjectType.SceneSeat == objType then
		Game.SceneSeatManager:ClickSeat(obj)
	elseif Game.GameObjectType.WeddingPhotoFrame == objType then
		Game.GameObjectManagers[objType]:OnClick(obj)
	elseif Game.GameObjectType.ScenePhotoFrame == objType then
		Game.GameObjectManagers[objType]:OnClick(obj)
	elseif Game.GameObjectType.SceneGuildFlag == objType then
		Game.GameObjectManagers[objType]:OnClick(obj)
	end
end

-- local CheckClickInterval = 0.3
-- local CheckClickCount = 3
-- local clickCount = 0
-- local checkClickTime = 0
local tempVector3 = LuaVector3.zero
function Game.Input_ClickTerrain(x, y, z)
	-- clickCount = clickCount + 1
	-- if 0 < checkClickTime then
	-- 	if CheckClickCount <= clickCount then
	-- 		FunctionSystem.InterruptMyself()
	-- 		clickCount = 0
	-- 		checkClickTime = Time.time + CheckClickInterval
	-- 	elseif Time.time >= checkClickTime then
	-- 		clickCount = 0
	-- 		checkClickTime = Time.time + CheckClickInterval
	-- 	end
	-- else
	-- 	checkClickTime = Time.time + CheckClickInterval
	-- end
	-- ManualControlled
	AQ_Stop(false)
	Game.Myself:Client_ManualControlled()
	Game.Myself:TryUseQuickRide()
	tempVector3:Set(x, y, z)
	Game.Myself:Client_MoveTo(tempVector3)
end
function Game.Input_JoyStick(x, y, z)
	-- ManualControlled
	AQ_Stop(false)
	Game.Myself:TryUseQuickRide()
	Game.Myself:Client_ManualControlled()
	
	tempVector3:Set(x, y, z)
	Game.Myself:Client_DirMove(tempVector3)
end
function Game.Input_JoyStickEnd()
	Game.Myself:Client_DirMoveEnd()
end

function Game.Input_WASD(x, y, z)
	-- ManualControlled
	Game.Myself:Client_ManualControlled()
	
	tempVector3:Set(x, y, z)
	Game.Myself:Client_DirMove(tempVector3)
end
function Game.Input_WASDEnd()
	Game.Myself:Client_DirMoveEnd()
end
-- input logic end

-- debug begin
function Game.Debug_Creature(guid)
	LogUtility.InfoFormat("<color=yellow>[Debug_Creature] Begin</color>: {0}", 
				guid)
	
	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		LogUtility.InfoFormat("No Creature: {0}", guid)
		return
	end
	LogUtility.InfoFormat("Name: {0}", creature.data and creature.data:GetName() or "No Name")
	LogUtility.InfoFormat("CullingID: {0}", creature.data and creature.data.cullingID or "No cullingID")

	local ai = creature.ai
	local assetRole = creature.assetRole
	if Game.Myself == creature then
		LogUtility.InfoFormat("current position: {0}", 
			creature:GetPosition())
		local currentCommand = ai.currentCmd
		LogUtility.InfoFormat("current command: {0}", 
			currentCommand and currentCommand.AIClass.ToString() or "nil")
		local nextCommand = ai.nextCmd
		LogUtility.InfoFormat("next command: {0}", 
			nextCommand and nextCommand.AIClass.ToString() or "nil")
		local nextCommand1 = ai.nextCmd1
		LogUtility.InfoFormat("next command 1: {0}", 
			nextCommand1 and nextCommand1.AIClass.ToString() or "nil")

		local creatureData = creature.data
		LogUtility.InfoFormat("noStiff: {0}", creatureData.noStiff)
		LogUtility.InfoFormat("noAttack: {0}", creatureData.noAttack)
		LogUtility.InfoFormat("noSkill: {0}", creatureData.noSkill)
		LogUtility.InfoFormat("noEffectMove: {0}", creatureData.noEffectMove)
		LogUtility.InfoFormat("noPicked: {0}", creatureData.noPicked)
		LogUtility.InfoFormat("noAccessable: {0}", creatureData.noAccessable)
		LogUtility.InfoFormat("noMove: {0}", creatureData.noMove)
		LogUtility.InfoFormat("noAction: {0}", creatureData.noAction)
		LogUtility.InfoFormat("noAttacked: {0}", creatureData.noAttacked)

		LogUtility.InfoFormat("NoAct: {0}", creatureData:NoAct())
		LogUtility.InfoFormat("Freeze: {0}", creatureData:Freeze())
		LogUtility.InfoFormat("FearRun: {0}", creatureData:FearRun())
		
		LogUtility.InfoFormat("Attack Speed: {0}", 
			creatureData:GetAttackSpeed())

		local currentMissionCommand = ai.autoAI_MissionCommand.currentCommand
		if nil ~= currentMissionCommand then
			LogUtility.Info("current mission command: ")
			currentMissionCommand:Log()
		else
			LogUtility.Info("current mission command: nil")
		end

		local leaderID = creature:Client_GetFollowLeaderID()
		if nil ~= leaderID then
			local leader = SceneCreatureProxy.FindCreature(leaderID)
			LogUtility.InfoFormat("Follow: {0}, {1}, {2}", 
				leaderID,
				leader and (leader.data and leader.data:GetName() or "NoN Name") or "nil",
				creature:Client_IsFollowHandInHand())
		end

		local handInHandFollowerGUID = creature:Client_GetHandInHandFollower()
		if nil ~= handInHandFollowerGUID then
			local handInHandFollower = SceneCreatureProxy.FindCreature(handInHandFollowerGUID)
			LogUtility.InfoFormat("HandInHand Follower: {0}, {1}", 
				handInHandFollowerGUID,
				handInHandFollower and (handInHandFollower.data and handInHandFollower.data:GetName() or "NoN Name") or "nil")
		end

		LogUtility.InfoFormat("Dress Info: \n{0}\n{1}\n limitCout={2}", 
			LogUtility.StringFormat(" dressedCount={0}\n undressedCount={1}", 
				Game.LogicManager_RoleDress.dressedCount,
				Game.LogicManager_RoleDress.undressedCount),
			LogUtility.StringFormat(" waitingDressedCount={0}\n waitingUndressed={1}", 
				#Game.LogicManager_RoleDress.waitingDressedCreatures,
				#Game.LogicManager_RoleDress.waitingUndressedCreatures),
			Game.LogicManager_RoleDress:GetLimitCount())
		local dressedCreatures = Game.LogicManager_RoleDress.dressedCreatures
		if nil ~= dressedCreatures and 0 < #dressedCreatures then
			for i=1, #dressedCreatures do
				local creatures = dressedCreatures[i]
				if nil ~= creatures and 0 < #creatures then
					for j=1, #creatures do
						LogUtility.InfoFormat("Dressed Creature: priority={0}, {1}", i, creatures[j].data:GetName())
					end
				end
			end
		end

		NSceneNpcProxy.Instance:ForEach(function(npc)
			LogUtility.InfoFormat("NPC: {0}, {1}", 
				npc.data.id, 
				npc.data:GetName())
		end)
	else
		local uniqueID = creature.data and creature.data.uniqueid or nil
		LogUtility.InfoFormat("uniqueID: {0}", LogUtility.ToString(uniqueID))

		local runningCmds = ai.runningCmds
		for k,v in pairs(runningCmds) do
			LogUtility.InfoFormat("running cmd: {0}", 
				v.AIClass.ToString())
		end
		local currentCmd = ai.currentCmd
		if nil ~= currentCmd then
			LogUtility.InfoFormat("current cmd: {0}", 
				currentCmd.AIClass.ToString())
		end

		local cmdQueue = ai.cmdQueue
		if nil ~= cmdQueue then
			for i=1, #cmdQueue do
				local cmd = cmdQueue[i]
				LogUtility.InfoFormat("cmd in queue: {0}, {1}", 
					i, cmd.AIClass.ToString())
			end
		end

		local creatureData = creature.data
		if nil ~= creatureData then
			LogUtility.InfoFormat("noStiff: {0}", creatureData.noStiff)
			LogUtility.InfoFormat("noAttack: {0}", creatureData.noAttack)
			LogUtility.InfoFormat("noSkill: {0}", creatureData.noSkill)
			LogUtility.InfoFormat("noEffectMove: {0}", creatureData.noEffectMove)
			LogUtility.InfoFormat("noPicked: {0}", creatureData.noPicked)
			LogUtility.InfoFormat("noAccessable: {0}", creatureData.noAccessable)
			LogUtility.InfoFormat("noMove: {0}", creatureData.noMove)
			LogUtility.InfoFormat("noAction: {0}", creatureData.noAction)
			LogUtility.InfoFormat("noAttacked: {0}", creatureData.noAttacked)

			LogUtility.InfoFormat("NoAct: {0}", creatureData:NoAct())
			LogUtility.InfoFormat("Freeze: {0}", creatureData:Freeze())
			LogUtility.InfoFormat("FearRun: {0}", creatureData:FearRun())

			LogUtility.InfoFormat("No Play Idle: {0}", 
				creatureData:NoPlayIdle())
			LogUtility.InfoFormat("No Play Show: {0}", 
				creatureData:NoPlayShow())
			LogUtility.InfoFormat("wait action: {0}", 
				creatureData.idleAction)
			LogUtility.InfoFormat("Attack Speed: {0}", 
				creatureData:GetAttackSpeed())
		end

		local handInHandLeaderGUID = creature.ai.idleAI_HandInHand.masterGUID
		if nil ~= handInHandLeaderGUID then
			local handInHandLeader = SceneCreatureProxy.FindCreature(handInHandLeaderGUID)
			LogUtility.InfoFormat("HandInHand Leader: {0}, {1}", 
				handInHandLeaderGUID,
				handInHandLeader and (handInHandLeader.data and handInHandLeader.data:GetName() or "NoN Name") or "nil")
		end

		LogUtility.InfoFormat("current action: {0}, {1}", 
			assetRole.action,
			assetRole.actionRaw)

		LogUtility.InfoFormat("bodyDisplay={0}, dressHideBody={1}", 
			assetRole.bodyDisplay,
			assetRole.dressHideBody)
		for part=1, Asset_Role.PartCount do
			LogUtility.InfoFormat("Part={0}, ID={1}, Loading={2}", 
				part,
				assetRole:GetPartID(part), 
				(nil ~= assetRole.loadTags[part]))
		end
	end

	local body = assetRole.complete.body
	if nil ~= body then
		if nil ~= body.mainSMR then
			LogUtility.InfoFormat("Body SMR Bounds: {0}", body.mainSMR.bounds)
		end
	end

	LogUtility.InfoFormat("<color=yellow>[Debug_Creature] End</color>: {0}", 
				guid)
end

function Game.TestHandInHand(guid)
	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		LogUtility.InfoFormat("No Creature: {0}", guid)
		return
	end
	if Game.Myself == creature then
		local followLeaderGUID = creature:Client_GetFollowLeaderID()
		if 0 ~= followLeaderGUID then
			local followType = 0
			if not creature.ai.autoAI_FollowLeader.subAI_HandInHand.on then
				followType = 1
			end
			creature:Client_SetFollowLeader(
				followLeaderGUID,
				followType)
			LogUtility.InfoFormat("Test HandInHand: {0}, {1}", 
				creature.ai.autoAI_FollowLeader.subAI_HandInHand.on,
				creature.data and creature.data:GetName() or "No Name")
		else
			LogUtility.InfoFormat("HandInHand not following: {0}", 
				creature.data and creature.data:GetName() or "No Name")
		end
	else
		if nil ~= creature.data 
			and creature.data:GetFeature_BeHold() then
			-- be holded
			if nil ~= creature.ai.idleAI_BeHolded then
				if 0 == creature.ai.idleAI_BeHolded.masterGUID then
					if nil ~= Game.Myself then
						creature.ai.idleAI_BeHolded:Request_Set(Game.Myself.data.id)
					end
				else
					creature.ai.idleAI_BeHolded:Request_Set(0)
				end
				LogUtility.InfoFormat("Test BeHolded: {0}, {1}", 
					creature.ai.idleAI_BeHolded.masterGUID,
					creature.data and creature.data:GetName() or "No Name")
			else
				LogUtility.InfoFormat("No BeHolded AI: {0}", 
					creature.data and creature.data:GetName() or "No Name")
			end
		else
			if nil ~= creature.ai.idleAI_HandInHand then
				if 0 == creature.ai.idleAI_HandInHand.masterGUID then
					if nil ~= Game.Myself then
						creature.ai.idleAI_HandInHand:Request_Set(Game.Myself.data.id)
					end
				else
					creature.ai.idleAI_HandInHand:Request_Set(0)
				end
				LogUtility.InfoFormat("Test HandInHand: {0}, {1}", 
					creature.ai.idleAI_HandInHand.masterGUID,
					creature.data and creature.data:GetName() or "No Name")
			else
				LogUtility.InfoFormat("No HandInHand AI: {0}", 
					creature.data and creature.data:GetName() or "No Name")
			end
		end
	end
end

local tempArray = {}
function Game.Debug_SetAttrs(guid, types, values)
	local creature = SceneCreatureProxy.FindCreature(guid)
	if nil == creature then
		LogUtility.InfoFormat("No Creature: {0}", guid)
		return
	end
	LogUtility.InfoFormat("Creature({0}) SetAttr", 
		creature.data and creature.data:GetName() or "NoName")

	for i=1,#types do
		local t = LogicManager_Creature_Props.NameMapID[types[i]]
		local v = values[i]
		LogUtility.InfoFormat("\t{0}: {1}", types[i], v)
		tempArray[i] = {type=t, value=v}
	end
	creature:Server_SetAttrs(tempArray)
	TableUtility.ArrayClear(tempArray)
end

function Game.OnDrawGizmos()
	Game.AreaTrigger_ExitPoint:OnDrawGizmos()
end

function Game.Push_TagsWithAlias(resCode, tags, alias)
	helplog("Push_TagsWithAlias",resCode,alias)
	for i=1,#tags do
		helplog("Push_TagsWithAlias","tags",tags[i])
	end
end

-- debug end
