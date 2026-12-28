VanishCam - camera test build
=============================

This build proves one thing: that VanishCam can appear as a camera on your
PC. The camera shows a moving test card. The webcam, the gestures and the
vanishing effect come in later builds.

You need Windows 11, with camera access switched on: Settings, Privacy &
security, Camera. Both "Camera access" and "Let desktop apps access your
camera" must be on. `vanishcam doctor` tells you if they are not.


Before you start
----------------

1. If you downloaded a zip, right-click it, choose Properties, tick
   "Unblock" and press OK. Then unzip it.
2. Keep all the files together in one folder.
3. Open a terminal in that folder.

Windows may warn that the publisher is unknown the first time you run
vanishcam.exe. The build is not signed yet. Choose "More info", then
"Run anyway".


Try it
------

  .\vanishcam start             the camera now appears in camera lists
  .\vanishcam selftest          opens the camera the way an app would and
                                checks the picture; it should say PASSED.
                                Run it while no app is using the camera:
                                Windows lets one app at a time read a camera
  .\vanishcam status

The first start adds the camera to Windows, and Windows asks for
administrator permission. That happens once, and again only after you update
VanishCam. If something is not right, this says what:

  .\vanishcam doctor

Then open the apps you use and choose the camera. Windows lists it as
"VanishCam (Windows Virtual Camera)"; the words in brackets are added by
Windows to every virtual camera.

  - Windows Camera app (switch camera with the button at the top right)
  - a browser: a webcam test page, then a Google Meet preview
  - Zoom: Settings, Video
  - Teams: Settings, Devices

You should see eight colour bars, a white line sweeping across, and a row of
squares counting along the bottom.

When you are done:

  .\vanishcam stop              the camera goes from camera lists


What to report
--------------

For each app: is the VanishCam camera in the list, and do you see the moving
test card? In Zoom or Teams, if you can, also check what the other side of a
call sees, not just your own preview.

If something does not work, send the output of these two commands:

  .\vanishcam selftest
  .\vanishcam logs


Removing it
-----------

  .\vanishcam camera uninstall

That removes the camera from Windows. Then delete the folder.

VanishCam makes no network connections. Nothing leaves your PC.
