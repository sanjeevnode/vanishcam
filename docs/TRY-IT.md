VanishCam - camera test build
=============================

This build proves one thing: that VanishCam can appear as a camera on your
PC. The camera shows a moving test card. The webcam, the gestures and the
vanishing effect come in later builds.

You need Windows 11.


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

  .\vanishcam doctor            checks what is in place
  .\vanishcam camera install    registers the camera; asks for administrator
                                permission, once
  .\vanishcam start             "VanishCam" now appears in camera lists
  .\vanishcam selftest          opens the camera the way an app would and
                                checks the picture
  .\vanishcam status

Then open the apps you use and choose the camera "VanishCam":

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

For each app: is "VanishCam" in the camera list, and do you see the moving
test card?

If something does not work, send the output of these two commands:

  .\vanishcam selftest
  .\vanishcam logs


Removing it
-----------

  .\vanishcam camera uninstall

That removes the camera from Windows. Then delete the folder.

VanishCam makes no network connections. Nothing leaves your PC.
